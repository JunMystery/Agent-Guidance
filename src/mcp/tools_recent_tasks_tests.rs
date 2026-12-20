use super::*;

#[test]
fn test_push_recent_task_ring_buffer() {
    let mut state = ServerState::new();
    assert!(state.recent_tasks.is_empty());

    state.push_recent_task("Task 1: Setup auth");
    assert_eq!(state.recent_tasks.len(), 1);
    assert_eq!(state.recent_tasks[0], "Task 1: Setup auth");

    // Consecutive duplicate should be ignored
    state.push_recent_task("Task 1: Setup auth");
    assert_eq!(state.recent_tasks.len(), 1);

    // Empty or generic should be ignored
    state.push_recent_task("");
    state.push_recent_task("general task");
    assert_eq!(state.recent_tasks.len(), 1);

    // Push more tasks
    state.push_recent_task("Task 2: Implement JWT");
    state.push_recent_task("Task 3: Add test suite");
    state.push_recent_task("Task 4: Fix token expiry");
    state.push_recent_task("Task 5: Refactor middleware");
    assert_eq!(state.recent_tasks.len(), 5);

    // 6th task should evict oldest (Task 1)
    state.push_recent_task("Task 6: Audit security");
    assert_eq!(state.recent_tasks.len(), 5);
    assert_eq!(state.recent_tasks[0], "Task 2: Implement JWT");
    assert_eq!(state.recent_tasks[4], "Task 6: Audit security");
}
