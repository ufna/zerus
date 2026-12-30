//! A project choice for one new child. The origin resolves the proven caller's
//! durable Swarm membership. The receiving CLI verifies the launch separately
//! from startup trust, before taking any session or provider locks.
use super::{infer_project::project_alive, store::Store};
use crate::state::{launch_identity::Allocation, parent_link};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteProject {
    parent: Value,
    swarm: String,
    target: String,
    project: String,
}

pub(crate) const ENV: &str = "HGS_CHILD_PROJECT";

fn peer_node<'a>(store: &'a Store, alias: &str) -> Option<&'a str> {
    let node = &store.peers.get(alias)?.node;
    let binding = store.bindings.get(alias)?;
    (store.imported
        && binding.verified
        && binding.id == *node
        && *node != store.node_id
        && super::catalog::uuid(node))
    .then_some(node)
}

impl RemoteProject {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn capture(
        config: &crate::config::Config,
        alias: &str,
        expected: Option<&str>,
        parent: Value,
    ) -> Option<Self> {
        if !config.dir.join("swarm/catalog.json").is_file() {
            return None;
        }
        let guard = super::LockedStore::load_scoped_until(
            config,
            std::time::Instant::now() + std::time::Duration::from_secs(3),
        )
        .ok()??;
        let project = Self::origin(&guard.data, alias, parent)?;
        expected
            .is_none_or(|id| id == project.target)
            .then_some(project)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn origin(store: &Store, alias: &str, mut parent: Value) -> Option<Self> {
        let target = peer_node(store, alias)?;
        if !parent_link::valid(&parent)
            || parent["source"] != "launch"
            || parent["machine"] != store.node_id
        {
            return None;
        }
        let membership = store
            .id_memberships
            .as_ref()?
            .resolve(
                &store.catalog,
                &store.node_id,
                parent["session_id"].as_str()?,
            )
            .ok()??;
        let project = membership.value.as_str()?;
        if membership.conflict || project == "ungrouped" || !project_alive(store, project) {
            return None;
        }
        parent["source"] = serde_json::json!("forwarded");
        Some(Self {
            parent,
            swarm: store.catalog.swarm_id.clone(),
            target: target.into(),
            project: project.into(),
        })
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn callback_peer(&self, config: &crate::config::Config) -> Option<String> {
        // Routing only. Do not lose the proof just because a catalog writer
        // is busy. Recheck all placement facts under the writer lock later.
        super::adoption::guard_load(config).ok()?;
        let bytes =
            super::read_regular(&config.dir.join("swarm/catalog.json"), 128 * 1024 * 1024).ok()?;
        let store: Store = serde_json::from_slice(&bytes).ok()?;
        store.catalog.validate().ok()?;
        let alias = self.route(&store)?;
        super::adoption::guard_load(config).ok()?;
        Some(alias.to_owned())
    }

    fn route<'a>(&self, store: &'a Store) -> Option<&'a str> {
        if self.target != store.node_id || self.swarm != store.catalog.swarm_id {
            return None;
        }
        let origin = self.parent["machine"].as_str()?;
        // Use the owning computer's verified SSH alias. The display host in
        // the forwarded link is never a connection instruction.
        let mut aliases = store.peers.iter().filter(|(_, peer)| peer.node == origin);
        let (alias, _) = aliases.next()?;
        (aliases.next().is_none() && peer_node(store, alias)? == origin).then_some(alias)
    }

    pub(crate) fn matches(&self, parent: &Value) -> bool {
        self.parent == *parent && parent["source"] == "forwarded" && parent_link::valid(parent)
    }

    /// The local replica may not have received the new parent's membership
    /// yet. A conflicting local choice, deletion or explicit unassignment wins.
    pub(super) fn destination(&self, store: &Store, parent: &Value) -> Option<String> {
        if !self.matches(parent)
            || self.route(store).is_none()
            || self.project == "ungrouped"
            || !project_alive(store, &self.project)
        {
            return None;
        }
        let origin = parent["machine"].as_str()?;
        let membership = store
            .id_memberships
            .as_ref()?
            .resolve(&store.catalog, origin, parent["session_id"].as_str()?)
            .ok()?;
        if membership.is_some_and(|m| m.conflict || m.value != self.project) {
            return None;
        }
        Some(self.project.clone())
    }

    // Only the verified metadata crosses the local terminal handoff. Bind
    // it to both allocated IDs and discard it before invoking native tools.
    pub(crate) fn handoff(&self, allocation: &Allocation) -> String {
        serde_json::json!([allocation.session(), allocation.run(), self]).to_string()
    }
    pub(crate) fn take(allocation: Option<&Allocation>) -> Option<Self> {
        let raw = std::env::var(ENV).ok()?;
        std::env::remove_var(ENV);
        let allocation = allocation?;
        if raw.len() > 8192 {
            return None;
        }
        let (id, run, project): (String, String, Self) = serde_json::from_str(&raw).ok()?;
        (id == allocation.session() && run == allocation.run()).then_some(project)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use crate::swarm::{
        catalog::{new_id, Catalog, Key},
        session_memberships::Memberships,
        store::{Binding, Peer},
    };
    use serde_json::json;

    fn connect(store: &mut Store, alias: &str, node: &str) {
        store.bindings.insert(
            alias.into(),
            Binding {
                id: node.into(),
                verified: true,
            },
        );
        store.peers.insert(
            alias.into(),
            Peer {
                node: node.into(),
                ..Default::default()
            },
        );
    }

    #[test]
    fn both_nodes_must_agree_on_the_identity_and_swarm() {
        let local = new_id();
        let other = new_id();
        let session = new_id();
        let mut catalog = Catalog::default();
        catalog
            .set(&local, Key::project("work", "alive"), json!(true))
            .unwrap();
        let mut graph = Memberships::empty(&catalog);
        graph
            .set(&catalog, &local, &local, &session, json!("work"))
            .unwrap();
        let mut src = Store {
            node_id: local.clone(),
            catalog,
            imported: true,
            bindings: Default::default(),
            peers: Default::default(),
            twins: Default::default(),
            id_memberships: Some(graph),
        };
        connect(&mut src, "there", &other);
        let mut parent = json!({"schema":1,"machine":local,"host":"display","session_id":session,
            "name":"codex/p/one","source":"launch","at":1,"run_id":"run","conversation_id":"conv"});
        let project = RemoteProject::origin(&src, "there", parent.clone()).unwrap();
        parent["source"] = json!("forwarded");
        assert!(RemoteProject::origin(&src, "there", parent.clone()).is_none());
        let mut dst = src.clone();
        dst.node_id = other;
        connect(&mut dst, "here", &local);
        let apply = |s: &Store| project.destination(s, &parent);
        assert_eq!(project.route(&dst), Some("here"));
        assert_eq!(apply(&dst).as_deref(), Some("work"));
        assert_eq!(apply(&src), None);
        let mut changed = parent.clone();
        changed["run_id"] = json!("different");
        assert_eq!(project.destination(&dst, &changed), None);
        let mut foreign = dst.clone();
        foreign.catalog.swarm_id = new_id();
        assert_eq!(apply(&foreign), None);
        let mut stale = dst.clone();
        stale.bindings.get_mut("here").unwrap().verified = false;
        assert_eq!(apply(&stale), None);
        let mut gone = dst.clone();
        gone.catalog
            .set(&local, Key::project("work", "alive"), json!(false))
            .unwrap();
        assert_eq!(apply(&gone), None);
        // Delivery can precede the parent's first membership sync. Known
        // changes, including a tombstone, must never use the captured value.
        dst.id_memberships = Some(Memberships::empty(&dst.catalog));
        assert_eq!(apply(&dst).as_deref(), Some("work"));
        for value in [json!("another"), json!("ungrouped"), Value::Null] {
            dst.id_memberships
                .as_mut()
                .unwrap()
                .set(&dst.catalog, &local, &local, &session, value)
                .unwrap();
            assert_eq!(apply(&dst), None);
        }
    }
}
