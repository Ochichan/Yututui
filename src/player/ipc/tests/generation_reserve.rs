use super::*;

#[test]
fn captured_ingress_generations_stay_distinct_when_watch_already_shows_latest() {
    let mut state = DispatchState::default();
    let load_b = reserve_captured_file_generation(&mut state, 2, Some(1));
    let load_c = reserve_captured_file_generation(&mut state, 2, Some(2));
    assert_eq!(
        (load_b, load_c),
        (1, 2),
        "watch latest=2 must not assign both queued loads generation 2"
    );
    assert_eq!(state.admitted_file_generation, 2);
    assert_eq!(state.issued_file_generation, 0);
}

#[test]
fn extra_load_reuses_owner_generation_when_already_inherited() {
    let mut state = DispatchState::default();
    inherit_owner_file_generation(&mut state, 2);
    assert_eq!(reserve_published_file_generation(&mut state, 2), 2);
    assert_eq!(state.admitted_file_generation, 2);
    assert_eq!(state.issued_file_generation, 2);
}
