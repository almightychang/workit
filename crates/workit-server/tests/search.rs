//! A search reads what every Work says now and which threads it watches.

#[allow(dead_code)]
mod fixture;

use fixture::{project, start, text};
use workit_core::{Actor, Work, WorkId};
use workit_server::Action;

#[test]
fn a_work_is_found_when_it_says_every_word() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let project = project(&dir, &mut workit);
    let [plan, fix] = ["the old plan", "Attention 병목을 찾는다"].map(|body| {
        let id = WorkId::new();
        workit.request(Action::CreateWork { id: id.clone(), work: Work::new(project.clone()), text: text(body) }).unwrap();
        id
    });
    workit.watch(fix.clone(), "https://github.com/Owner/Name/pull/7").unwrap();
    let work = workit.load().unwrap().works[&plan].clone();
    workit.request(Action::Apply { actor: Actor::Outside, id: plan.clone(), work, text: text("a new design") }).unwrap();

    for query in ["NEW design", &plan.to_string()] {
        assert_eq!(workit.search(query).unwrap(), std::slice::from_ref(&plan), "{query}");
    }
    for query in ["attention", "병목", "7 owner/name", "pull/7 repo", "https://github.com/owner/name/pull/7"] {
        assert_eq!(workit.search(query).unwrap(), std::slice::from_ref(&fix), "{query}");
    }
    assert_eq!(workit.search("repo title").unwrap().len(), 2, "both say their project and title");
    for query in ["old", "attention design", "pull/8", "100%", "a_new"] {
        assert!(workit.search(query).unwrap().is_empty(), "{query}");
    }
}
