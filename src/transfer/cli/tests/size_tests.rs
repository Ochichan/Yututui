use super::*;

#[test]
fn run_reports_usage_without_starting_runtime_for_parse_failures() {
    assert_eq!(run(&[]), EXIT_USAGE);
    assert_eq!(run(&["--help".to_owned()]), EXIT_OK);
    assert_eq!(run(&["unknown".to_owned()]), EXIT_USAGE);
    assert_eq!(
        run(&["list".to_owned(), "unknown-side".to_owned()]),
        EXIT_USAGE
    );
    assert_eq!(
        run(&["import".to_owned(), "not-a-source".to_owned()]),
        EXIT_USAGE
    );
}
