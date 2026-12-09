use crate::util::process::ProcessProfile;

/// Owns a child's process group (Unix) or kill-on-close Job Object (Windows) so helper descendants
/// cannot outlive the caller. Must terminate before dropping the child (Windows fallback borrows its handle).
pub(crate) struct ChildTreeGuard {
    #[cfg(unix)]
    pgid: Option<libc::pid_t>,
    #[cfg(windows)]
    job: Option<isize>,
    #[cfg(windows)]
    process: Option<isize>,
    armed: bool,
}

impl ChildTreeGuard {
    pub(crate) fn for_std(child: &std::process::Child, profile: ProcessProfile) -> Self {
        if !matches!(profile, ProcessProfile::Media | ProcessProfile::YtDlp) {
            return Self::unarmed();
        }

        #[cfg(windows)]
        let process = {
            use std::os::windows::io::AsRawHandle;
            Some(child.as_raw_handle() as isize)
        };
        Self::armed(
            #[cfg(unix)]
            Some(child.id()).and_then(|id| libc::pid_t::try_from(id).ok()),
            #[cfg(windows)]
            process,
        )
    }

    pub(crate) fn for_tokio(child: &tokio::process::Child, profile: ProcessProfile) -> Self {
        if !matches!(profile, ProcessProfile::Media | ProcessProfile::YtDlp) {
            return Self::unarmed();
        }

        #[cfg(windows)]
        let process = child.raw_handle().map(|handle| handle as isize);
        Self::armed(
            #[cfg(unix)]
            child.id().and_then(|id| libc::pid_t::try_from(id).ok()),
            #[cfg(windows)]
            process,
        )
    }

    fn armed(
        #[cfg(unix)] pgid: Option<libc::pid_t>,
        #[cfg(windows)] process: Option<isize>,
    ) -> Self {
        #[cfg(windows)]
        let job = match process {
            Some(process) => super::process::create_child_job(process),
            None => {
                tracing::warn!(
                    "child exited before its process handle could be assigned to a Job Object; \
                     relying on the direct-child kill-on-drop fallback"
                );
                None
            }
        };
        Self {
            #[cfg(unix)]
            pgid,
            #[cfg(windows)]
            job,
            #[cfg(windows)]
            process,
            armed: true,
        }
    }

    fn unarmed() -> Self {
        Self {
            #[cfg(unix)]
            pgid: None,
            #[cfg(windows)]
            job: None,
            #[cfg(windows)]
            process: None,
            armed: false,
        }
    }

    /// Verifies tree isolation before mpv spawn; on Windows returns the duplicated inner Job handle.
    pub(crate) fn guardian_token(&self) -> std::io::Result<Option<u64>> {
        if !self.armed {
            return Err(std::io::Error::other("guardian tree guard is not armed"));
        }

        #[cfg(unix)]
        {
            if self.pgid.is_none() {
                return Err(std::io::Error::other(
                    "guardian has no isolated process group",
                ));
            }
            Ok(None)
        }

        #[cfg(windows)]
        {
            self.job
                .ok_or_else(|| std::io::Error::other("guardian Job Object assignment failed"))?;
            let process = self
                .process
                .ok_or_else(|| std::io::Error::other("guardian process handle is unavailable"))?;
            super::process::create_guardian_inner_job(process).map(Some)
        }

        #[cfg(not(any(unix, windows)))]
        Err(std::io::Error::other(
            "strict guardian process trees are unsupported on this platform",
        ))
    }

    pub(crate) fn terminate(&mut self) {
        if !self.armed {
            return;
        }
        #[cfg(unix)]
        if let Some(pgid) = self.pgid {
            super::process::terminate_process_group(pgid);
        }
        #[cfg(windows)]
        match self.job.take() {
            Some(job) => super::process::close_child_job(job),
            None => {
                // Direct-child fallback when host parent Job prevents nested Job assignment.
                if let Some(process) = self.process {
                    super::process::terminate_child_process(process);
                } else {
                    tracing::warn!(
                        "child has no Windows process handle; relying on kill-on-drop fallback"
                    );
                }
            }
        }
        #[cfg(windows)]
        {
            self.process = None;
        }
        self.armed = false;
    }

    /// Disarms pgid tracking without signaling before `Child::wait` can release the pid for reuse.
    #[cfg(unix)]
    pub(crate) fn release_without_termination(&mut self) {
        self.pgid = None;
        self.armed = false;
    }

    #[cfg(all(test, windows))]
    pub(crate) fn owns_job(&self) -> bool {
        self.job.is_some()
    }
}

impl Drop for ChildTreeGuard {
    fn drop(&mut self) {
        self.terminate();
    }
}
