use super::*;

fn document() -> ContextDoc {
    let task = json!({
        "id":"task-1",
        "title":"Keep the board fast",
        "outcome":"Existing outcome",
        "status":"planned",
        "assignee":"worker",
        "priority":"high",
        "parent_id":"root-task",
        "updated_at":"2026-08-19T10:00:00Z",
        "blocked_by":["dependency"],
        "waiting_on":"actor",
        "handoff_to":"reviewer",
        "task_type":"standard",
        "notes":"large private notes",
        "checklist":[{"id":"check-1","text":"measure","status":"in_progress"}],
        "custom_detail":"full-only custom field"
    })
    .as_object()
    .cloned()
    .expect("task object");
    ContextDoc {
        tasks: vec![task],
        ..ContextDoc::default()
    }
}

#[test]
fn only_the_callers_bootstrap_receives_recovery_times() {
    let mut doc = document();
    for id in ["worker", "Worker"] {
        doc.agent_states.insert(
            id.to_owned(),
            Map::from_iter([("recovery_times".into(), json!({"execution":id}))]),
        );
    }
    let request = json!({"by":"worker","actor_id":"Worker","read_for":"bootstrap"});
    let args = request.as_object().expect("args");
    let recovery = project(doc.clone(), "v1".into(), "summary", args);
    assert_eq!(
        recovery["agent_states"],
        json!([{"id":"worker","recovery_times":{"execution":"worker"}}])
    );
    let ordinary = json!([{"id":"Worker"},{"id":"worker"}]);
    for detail in ["overview", "summary", "full"] {
        assert_eq!(
            project(doc.clone(), "v1".into(), detail, &Map::new())["agent_states"],
            ordinary
        );
    }
    let page = Page {
        limit: 1,
        after: 0,
        max_bytes: None,
        include_archived: false,
    };
    assert_eq!(
        project_page(doc, "v1".into(), "summary", &page).expect("page")["agent_states"],
        ordinary
    );
}

#[test]
fn resolved_dependencies_use_the_full_document_before_paging() {
    let tasks = [
        json!({"id":"T001","status":"done"}),
        json!({"id":"T002","status":"planned","blocked_by":["T001"]}),
    ]
    .map(|task| task.as_object().expect("task").clone())
    .to_vec();
    let doc = ContextDoc {
        tasks,
        ..ContextDoc::default()
    };
    let before = doc.clone();
    for detail in ["summary", "full"] {
        let result = project(doc.clone(), "v1".into(), detail, &Map::new());
        let task = &result["coordination"]["tasks"][1];
        assert_eq!(task["blocked_by"], json!(["T001"]));
        assert_eq!(task["open_blocked_by"], json!([]));
        assert_eq!(result["tasks_summary"]["blocked"], 0);
        if detail == "full" {
            assert_eq!(result["attention"]["blocked"], json!([]));
        }
        let page = project_page(
            doc.clone(),
            "v1".into(),
            detail,
            &Page {
                limit: 1,
                after: 1,
                max_bytes: None,
                include_archived: false,
            },
        )
        .expect("page");
        assert_eq!(page["coordination"]["tasks"][0]["id"], "T002");
        assert_eq!(
            page["coordination"]["tasks"][0]["open_blocked_by"],
            json!([])
        );
        assert_eq!(page["tasks_summary"]["blocked"], 0);
    }
    assert_eq!(doc.tasks, before.tasks);
}
