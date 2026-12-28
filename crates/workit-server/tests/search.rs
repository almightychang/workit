//! A search reads what every Work says now and which threads it watches.

#[allow(dead_code)]
mod fixture;

use fixture::{project, start, text};
use workit_core::{Actor, Work, WorkId};
use workit_server::Action;

#[test]
fn a_search_reads_each_works_latest_text_and_the_threads_it_watches() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let project = project(&dir, &mut workit);
    let [first, second] = ["the old plan", "another"].map(|body| {
        let id = WorkId::new();
        workit.request(Action::CreateWork { id: id.clone(), work: Work::new(project.clone()), text: text(body) }).unwrap();
        id
    });
    workit.watch(second.clone(), "https://github.com/owner/name/pull/7").unwrap();
    let work = workit.load().unwrap().works[&first].clone();
    workit.request(Action::Apply { actor: Actor::Outside, id: first.clone(), work, text: text("a new design") }).unwrap();

    assert_eq!(workit.search("NEW design").unwrap(), [first.to_string()]);
    assert!(workit.search("old").unwrap().is_empty(), "a version since replaced is not searched");
    assert_eq!(workit.search("#7 repo").unwrap(), [second.to_string()]);
}
