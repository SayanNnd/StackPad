#[test]
fn project_detail_groups_instances_and_inspector_in_labelled_content() {
    let html = include_str!("../ui/index.html");
    let mut stack: Vec<(&str, bool, bool, bool)> = Vec::new();
    let mut shared_content = false;

    for part in html.split('<').skip(1) {
        let Some((tag, _)) = part.split_once('>') else {
            continue;
        };
        let name = tag.split_whitespace().next().unwrap_or("");
        if let Some(closing) = name.strip_prefix('/') {
            if matches!(closing, "div" | "section") {
                let entry = stack.pop();
                assert_eq!(entry.map(|entry| entry.0), Some(closing));
                if let Some((_, true, instances, inspector)) = entry {
                    shared_content |= instances && inspector;
                }
            }
            continue;
        }
        if !matches!(name, "div" | "section") {
            continue;
        }

        let content = tag
            .split("class=\"")
            .nth(1)
            .and_then(|value| value.split('"').next())
            .is_some_and(|classes| {
                classes
                    .split_whitespace()
                    .any(|class| class == "detail-content")
            })
            && (tag.contains("aria-label=\"") || tag.contains("aria-labelledby=\""));
        stack.push((name, content, false, false));
        for (_, is_content, instances, inspector) in &mut stack {
            if *is_content {
                *instances |= tag.contains("id=\"detail-instances\"");
                *inspector |= tag.contains("id=\"inspector\"");
            }
        }
    }

    assert!(
        shared_content,
        "cannot find shared labelled detail-content wrapper containing both instances and inspector"
    );
}
