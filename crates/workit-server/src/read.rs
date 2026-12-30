//! What a client may read of Works, as the protocol has it.

use workit_core::document::Reference;
use workit_core::{Program, Relation, RelationKind, SandboxId, State, WorkId, Workspace, refused};
use workit_protocol::{Changed, Kept, Link, Listed, Neighbor, Now, Place, Project, Revision, Work};

use crate::store::Version;
use crate::{Error, Workit, targets, threads};

impl Workit {
    /// Every project, by name.
    pub fn projects(&self) -> Result<Vec<Project>, Error> {
        let state = self.load()?;
        let mut projects: Vec<Project> =
            state.projects.values().map(|project| Project { name: project.name.to_string(), url: project.url.to_string() }).collect();
        projects.sort_by(|one, other| one.name.cmp(&other.name));
        Ok(projects)
    }

    /// Every Work, by project, then status, then age.
    pub fn works(&self) -> Result<Vec<Listed>, Error> {
        let (state, latest) = (self.load()?, self.latest()?);
        let project_of = |work: &workit_core::Work| &state.projects[&work.project].name;
        let mut works: Vec<_> = state.works.iter().collect();
        works.sort_by_key(|(id, work)| (project_of(work), work.status, latest[*id].created));
        let listed = |(id, work): (&WorkId, &workit_core::Work)| Listed {
            id: id.clone(),
            project: project_of(work).to_string(),
            status: work.status,
            title: latest[id].title.clone(),
            blocked: state.is_blocked(work),
        };
        Ok(works.into_iter().map(listed).collect())
    }

    /// The Work as it is, or as its revision `at` left it.
    pub fn show(&self, id: &WorkId, at: Option<u32>) -> Result<Work, Error> {
        let state = self.load()?;
        let (revision, work, text) = match at {
            None => {
                let (revision, text) = self.text(id)?;
                (revision, state.work(id)?.clone(), text)
            }
            Some(at) => {
                let old = self.versions(id)?.into_iter().find(|version| version.revision == at);
                let Version { revision, work, text, .. } = old.ok_or(refused!("{id} has no revision {at}"))?;
                (revision, work, text)
            }
        };
        Ok(Work {
            revision,
            status: work.status,
            project: state.projects[&work.project].name.to_string(),
            created: text.created.to_string(),
            blocked_by: targets(&work, RelationKind::BlockedBy),
            derives_from: targets(&work, RelationKind::DerivesFrom),
            title: text.title,
            body: text.body,
            now: if at.is_none() { Some(self.around(&state, id)?) } else { None },
        })
    }

    fn around(&self, state: &State, id: &WorkId) -> Result<Now, Error> {
        let kept = self.documents(id)?.into_iter().map(|document| Kept {
            name: document.name.to_string(),
            bytes: document.text.len() as u64,
            at: document.at,
        });
        let agent = state.agent_in(&Workspace::Work(id.clone())).map(|(_, agent)| agent);
        Ok(Now {
            agent: agent.and_then(|agent| agent.sandbox.clone()),
            account: agent.map(|agent| agent.account.clone()),
            shells: state.shells_of(id).cloned().collect(),
            threads: threads(state, id),
            documents: kept.collect(),
        })
    }

    /// The Work's revisions, oldest first.
    pub fn revisions(&self, id: &WorkId) -> Result<Vec<Revision>, Error> {
        self.load()?.work(id)?;
        let revision = |version: Version| Revision { number: version.revision, at: version.at, status: version.work.status, title: version.text.title };
        Ok(self.versions(id)?.into_iter().map(revision).collect())
    }

    /// The Works related to this one either way, by link and then id.
    pub fn neighbors(&self, id: &WorkId) -> Result<Vec<Neighbor>, Error> {
        let (state, latest) = (self.load()?, self.latest()?);
        let outgoing = state.work(id)?.relations.iter().map(|relation| match relation {
            Relation::BlockedBy(other) => (Link::BlockedBy, other),
            Relation::DerivesFrom(other) => (Link::DerivesFrom, other),
        });
        let incoming = state.works.iter().flat_map(|(other, work)| {
            work.relations.iter().filter_map(move |relation| match relation {
                Relation::BlockedBy(target) if target == id => Some((Link::Blocks, other)),
                Relation::DerivesFrom(target) if target == id => Some((Link::DerivesInto, other)),
                _ => None,
            })
        });
        let mut links: Vec<(Link, &WorkId)> = outgoing.chain(incoming).collect();
        links.sort();
        let neighbor = |(link, other): (Link, &WorkId)| Neighbor {
            link,
            id: other.clone(),
            status: state.works[other].status,
            title: latest[other].title.clone(),
        };
        Ok(links.into_iter().map(neighbor).collect())
    }

    /// What changed on the threads the Work watches, oldest first.
    pub fn changed(&self, id: &WorkId) -> Result<Vec<Changed>, Error> {
        self.load()?.work(id)?;
        let changes = self.changes(id)?.into_iter();
        Ok(changes.map(|seen| Changed { at: seen.at, thread: seen.thread.to_string(), change: seen.change }).collect())
    }

    /// The document's text.
    pub fn document(&self, document: &Reference) -> Result<String, Error> {
        let kept = self.documents(&document.work)?.into_iter().find(|kept| kept.name == document.name);
        Ok(kept.ok_or(refused!("no document {document}"))?.text)
    }

    /// What runs in the sandbox a client asks from.
    pub fn place(&self, caller: Option<SandboxId>) -> Result<Place, Error> {
        let sandbox = caller.ok_or(refused!("not in a sandbox"))?;
        let state = self.load()?;
        let program = state.program_in(&sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?;
        let workspace = state.workspace_of(&program);
        let agent = match &program {
            Program::Agent(id) => Some(state.agent(id)?),
            Program::Shell(_) => None,
        };
        Ok(Place { sandbox, workspace, account: agent.map(|agent| agent.account.clone()), session: agent.map(|agent| agent.session.clone()) })
    }
}
