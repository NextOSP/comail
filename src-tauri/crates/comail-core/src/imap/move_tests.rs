use super::*;

#[test]
fn copy_fallback_requires_uidplus_and_never_replaces_advertised_move() {
    assert_eq!(plan_move(true, false).unwrap(), MovePlan::Move);
    assert_eq!(plan_move(true, true).unwrap(), MovePlan::Move);
    assert_eq!(plan_move(false, true).unwrap(), MovePlan::CopyDeleteExpunge);
    assert!(matches!(
        plan_move(false, false),
        Err(CoreError::ActionRejected(_))
    ));
}
