use super::{QueueModel, TrackModel};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueDelta {
    base_rev: u64,
    rev: u64,
    start: usize,
    remove: usize,
    insert: Vec<TrackModel>,
}

impl QueueDelta {
    pub(crate) fn between(old: &QueueModel, new: &QueueModel) -> Option<Self> {
        let start = old
            .items
            .iter()
            .zip(&new.items)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old.items[start..]
            .iter()
            .rev()
            .zip(new.items[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if start + suffix == 0 {
            return None;
        }
        Some(Self {
            base_rev: old.rev,
            rev: new.rev,
            start,
            remove: old.items.len() - start - suffix,
            insert: new.items[start..new.items.len() - suffix].to_vec(),
        })
    }

    pub(crate) fn advance(&self, (rev, len): (u64, usize)) -> Option<(u64, usize)> {
        if rev != self.base_rev || self.start.checked_add(self.remove)? > len {
            return None;
        }
        let next_len = (len - self.remove).checked_add(self.insert.len())?;
        (next_len <= crate::queue::Queue::max_len()).then_some((self.rev, next_len))
    }

    pub(crate) fn apply(self, queue: &mut QueueModel) -> bool {
        if self.advance((queue.rev, queue.items.len())).is_none() {
            return false;
        }
        queue
            .items
            .splice(self.start..self.start + self.remove, self.insert);
        queue.rev = self.rev;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::proto::{PushEvent, ServerFrame, Topic};

    fn track(i: usize) -> TrackModel {
        serde_json::from_value(serde_json::json!({
            "video_id":format!("id-{i}"),
            "title":format!("Title {i}"),
            "artist":"Artist",
            "source":"youtube",
            "duration_ms":180000
        }))
        .unwrap()
    }

    #[test]
    fn queue_splices_preserve_duplicate_ids_and_metadata() {
        let mut repeated = track(0);
        repeated.favorite = true;
        let alphabet = [track(0), repeated];
        let sequence = |bits: u32, rev| QueueModel {
            rev,
            items: (0..bits.ilog2())
                .map(|i| alphabet[((bits >> i) & 1) as usize].clone())
                .collect(),
        };
        for old in 1..64 {
            for new in 1..64 {
                let mut base = sequence(old, 40);
                let target = sequence(new, 82);
                let Some(delta) = QueueDelta::between(&base, &target) else {
                    assert!(
                        base.items.is_empty()
                            || target.items.is_empty()
                            || (base.items.first() != target.items.first()
                                && base.items.last() != target.items.last())
                    );
                    continue;
                };
                assert!(delta.apply(&mut base));
                assert_eq!(base, target);
            }
        }
    }

    #[test]
    fn invalid_queue_splices_leave_the_baseline_intact() {
        let queue = QueueModel {
            rev: 7,
            items: vec![track(0)],
        };
        let valid = QueueDelta {
            base_rev: 7,
            rev: 9,
            start: 0,
            remove: 1,
            insert: vec![],
        };
        for invalid in [
            QueueDelta {
                base_rev: 9,
                ..valid.clone()
            },
            QueueDelta {
                start: usize::MAX,
                ..valid.clone()
            },
            QueueDelta {
                remove: 2,
                ..valid.clone()
            },
            QueueDelta {
                remove: 0,
                insert: vec![track(1); crate::queue::Queue::max_len()],
                ..valid
            },
        ] {
            let mut copy = queue.clone();
            assert!(!invalid.apply(&mut copy));
            assert_eq!(copy, queue);
        }
    }

    #[test]
    fn append_stream_uses_less_than_a_fifth_of_snapshot_wire_bytes() {
        let encode = |seq, event| {
            let mut bytes = serde_json::to_vec(&ServerFrame::Event {
                seq,
                topic: Topic::Queue,
                event,
            })
            .unwrap();
            bytes.push(b'\n');
            bytes
        };
        let mut applied = QueueModel {
            rev: 1,
            items: (0..100).map(track).collect(),
        };
        let mut full_bytes = encode(
            1,
            PushEvent::QueueSnapshot {
                model: applied.clone(),
            },
        )
        .len();
        let mut patch_bytes = full_bytes;
        for i in 100..200 {
            let mut next = applied.clone();
            next.rev += 1;
            next.items.push(track(i));
            full_bytes += encode(
                next.rev,
                PushEvent::QueueSnapshot {
                    model: next.clone(),
                },
            )
            .len();
            let delta = QueueDelta::between(&applied, &next).unwrap();
            let bytes = encode(next.rev, PushEvent::QueueDelta { delta });
            patch_bytes += bytes.len();
            let ServerFrame::Event {
                event: PushEvent::QueueDelta { delta },
                ..
            } = serde_json::from_slice(&bytes).unwrap()
            else {
                panic!()
            };
            assert!(delta.apply(&mut applied));
            assert_eq!(applied, next);
        }
        eprintln!("queue append snapshots={full_bytes} delta={patch_bytes}");
        assert!(patch_bytes * 5 < full_bytes);
    }
}
