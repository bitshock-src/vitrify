//! The SDD graph, from `depends_on`.
//!
//! An edge `a → b` says that SDD `a`'s commands read SDD `b`'s code: `b` is
//! upstream of `a`. The graph gives:
//!
//! - an order with every SDD after its upstream SDDs (Kahn's algorithm,
//!   ready SDDs taken by slug); SDDs on or behind a cycle, which have no such
//!   place, follow in slug order;
//! - each SDD's transitive upstream and downstream sets;
//! - the `depends_on` entries that name no SDD;
//! - every cycle, one per strongly connected component, as the path that
//!   closes it: from the component's first slug, following `depends_on` in
//!   slug order, back to itself (`a → b → a`; a self-cycle is `a → a`).
//!
//! Everything is deterministic: the same specs give the same order, sets and
//! paths.

use std::collections::{BTreeSet, VecDeque};
use std::fmt;

use crate::spec::Repo;

/// A cycle among SDDs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Cycle {
    /// The path that closes it: first and last are the same slug.
    pub path: Vec<String>,
    /// Every SDD of its strongly connected component, sorted: each is on a
    /// cycle.
    pub members: Vec<String>,
}

impl fmt::Display for Cycle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.path.join(" → "))
    }
}

/// A `depends_on` entry naming no SDD.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnknownDep {
    /// The SDD whose `depends_on` has it.
    pub sdd: String,
    /// The slug it names.
    pub slug: String,
}

/// The SDD graph.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    /// Every slug, sorted; node `i` is `slugs[i]`.
    slugs: Vec<String>,
    /// Direct upstream nodes of each node, sorted.
    deps: Vec<Vec<usize>>,
    /// Transitive upstream of each node, without itself.
    up: Vec<BTreeSet<usize>>,
    /// Transitive downstream of each node, without itself.
    down: Vec<BTreeSet<usize>>,
    order: Vec<usize>,
    rank: Vec<usize>,
    cycles: Vec<Cycle>,
    unknown: Vec<UnknownDep>,
}

impl Graph {
    /// The graph over `(slug, depends_on)` pairs. A slug given twice keeps
    /// its first entry.
    pub fn new<'a, I, D>(nodes: I) -> Graph
    where
        I: IntoIterator<Item = (&'a str, D)>,
        D: IntoIterator<Item = &'a str>,
    {
        let mut given: Vec<(&str, Vec<&str>)> = Vec::new();
        for (slug, deps) in nodes {
            if !given.iter().any(|(s, _)| *s == slug) {
                given.push((slug, deps.into_iter().collect()));
            }
        }
        given.sort_by(|a, b| a.0.cmp(b.0));
        let slugs: Vec<String> = given.iter().map(|(s, _)| s.to_string()).collect();
        let index = |s: &str| slugs.binary_search_by(|x| x.as_str().cmp(s)).ok();
        let n = slugs.len();
        let mut deps = vec![Vec::new(); n];
        let mut unknown = Vec::new();
        for (i, (slug, ds)) in given.iter().enumerate() {
            for d in ds {
                match index(d) {
                    Some(j) => deps[i].push(j),
                    None => unknown.push(UnknownDep {
                        sdd: slug.to_string(),
                        slug: d.to_string(),
                    }),
                }
            }
            deps[i].sort_unstable();
            deps[i].dedup();
        }

        // transitive upstream by breadth-first search from each node
        let mut up = vec![BTreeSet::new(); n];
        for (i, set) in up.iter_mut().enumerate() {
            let mut queue: VecDeque<usize> = deps[i].iter().copied().collect();
            while let Some(j) = queue.pop_front() {
                if set.insert(j) {
                    queue.extend(deps[j].iter().copied());
                }
            }
        }
        let on_cycle: Vec<bool> = (0..n).map(|i| up[i].contains(&i)).collect();
        let mut down = vec![BTreeSet::new(); n];
        for (i, set) in up.iter_mut().enumerate() {
            set.remove(&i);
            for &j in set.iter() {
                down[j].insert(i);
            }
        }

        // Kahn's order, ready nodes by slug
        let mut dependents = vec![Vec::new(); n];
        for (i, ds) in deps.iter().enumerate() {
            for &d in ds {
                dependents[d].push(i);
            }
        }
        let mut pending: Vec<usize> = deps.iter().map(Vec::len).collect();
        let mut ready: BTreeSet<usize> = (0..n).filter(|&i| pending[i] == 0).collect();
        let mut order = Vec::with_capacity(n);
        while let Some(i) = ready.pop_first() {
            order.push(i);
            for &m in &dependents[i] {
                pending[m] -= 1;
                if pending[m] == 0 {
                    ready.insert(m);
                }
            }
        }
        let placed: BTreeSet<usize> = order.iter().copied().collect();
        order.extend((0..n).filter(|i| !placed.contains(i)));
        let mut rank = vec![0; n];
        for (r, &i) in order.iter().enumerate() {
            rank[i] = r;
        }

        // one cycle per strongly connected component, from its first slug
        let mut cycles = Vec::new();
        let mut seen = vec![false; n];
        for i in (0..n).filter(|&i| on_cycle[i]) {
            if seen[i] {
                continue;
            }
            let comp: BTreeSet<usize> = std::iter::once(i)
                .chain(up[i].iter().copied().filter(|&j| up[j].contains(&i)))
                .collect();
            for &j in &comp {
                seen[j] = true;
            }
            let path = closing_path(i, &deps, &comp);
            cycles.push(Cycle {
                path: path.into_iter().map(|j| slugs[j].clone()).collect(),
                members: comp.iter().map(|&j| slugs[j].clone()).collect(),
            });
        }

        Graph {
            slugs,
            deps,
            up,
            down,
            order,
            rank,
            cycles,
            unknown,
        }
    }

    /// The graph of a repository's SDDs. An SDD at another schema version is
    /// a node with no `depends_on`, so naming it is no unknown slug.
    pub fn from_repo(repo: &Repo) -> Graph {
        Graph::new(repo.slugs().into_iter().filter_map(|s| {
            let sdd = repo.sdd(s)?;
            Some((sdd.slug.as_str(), sdd.depends_on.iter().map(String::as_str)))
        }))
    }

    fn index(&self, slug: &str) -> Option<usize> {
        self.slugs.binary_search_by(|x| x.as_str().cmp(slug)).ok()
    }

    fn names(&self, set: impl IntoIterator<Item = usize>) -> Vec<&str> {
        let mut v: Vec<usize> = set.into_iter().collect();
        v.sort_by_key(|&i| self.rank[i]);
        v.into_iter().map(|i| self.slugs[i].as_str()).collect()
    }

    /// Every slug, sorted.
    pub fn slugs(&self) -> &[String] {
        &self.slugs
    }

    /// Every slug, upstream first.
    pub fn order(&self) -> Vec<&str> {
        self.order.iter().map(|&i| self.slugs[i].as_str()).collect()
    }

    /// The SDD's position in [`Graph::order`].
    pub fn rank(&self, slug: &str) -> Option<usize> {
        self.index(slug).map(|i| self.rank[i])
    }

    /// The SDDs `depends_on` names directly, known ones only, upstream first.
    pub fn depends_on(&self, slug: &str) -> Vec<&str> {
        self.index(slug)
            .map(|i| self.names(self.deps[i].iter().copied()))
            .unwrap_or_default()
    }

    /// Every SDD upstream of `slug`, transitively, without itself; upstream
    /// first.
    pub fn upstream(&self, slug: &str) -> Vec<&str> {
        self.index(slug)
            .map(|i| self.names(self.up[i].iter().copied()))
            .unwrap_or_default()
    }

    /// Every SDD downstream of `slug`, transitively, without itself; upstream
    /// first.
    pub fn downstream(&self, slug: &str) -> Vec<&str> {
        self.index(slug)
            .map(|i| self.names(self.down[i].iter().copied()))
            .unwrap_or_default()
    }

    /// Every cycle, ordered by its first slug.
    pub fn cycles(&self) -> &[Cycle] {
        &self.cycles
    }

    /// The `depends_on` entries that name no SDD, by SDD then file order.
    pub fn unknown(&self) -> &[UnknownDep] {
        &self.unknown
    }

    /// The cycles `slug` is on.
    pub fn cycles_of(&self, slug: &str) -> Vec<&Cycle> {
        self.cycles
            .iter()
            .filter(|c| c.members.iter().any(|m| m == slug))
            .collect()
    }
}

/// The path that closes a cycle through `start` inside `comp`: a depth-first
/// search from `start`, upstream nodes by slug, until an edge leads back.
fn closing_path(start: usize, deps: &[Vec<usize>], comp: &BTreeSet<usize>) -> Vec<usize> {
    let mut visited = BTreeSet::from([start]);
    let mut path: Vec<(usize, usize)> = vec![(start, 0)];
    while let Some(&(v, at)) = path.last() {
        let Some(&w) = deps[v].get(at) else {
            path.pop();
            continue;
        };
        if let Some(top) = path.last_mut() {
            top.1 += 1;
        }
        if w == start {
            let mut out: Vec<usize> = path.iter().map(|(v, _)| *v).collect();
            out.push(start);
            return out;
        }
        if comp.contains(&w) && visited.insert(w) {
            path.push((w, 0));
        }
    }
    // a component on a cycle always has a path back to each member
    vec![start, start]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(edges: &[(&'static str, &[&'static str])]) -> Graph {
        Graph::new(edges.iter().map(|(s, d)| (*s, d.iter().copied())))
    }

    #[test]
    fn orders_upstream_first_ties_by_slug() {
        let g = graph(&[
            ("web", &["api", "calc"]),
            ("api", &["calc"]),
            ("calc", &[]),
            ("docs", &[]),
            ("zeta", &[]),
        ]);
        assert_eq!(g.order(), vec!["calc", "api", "docs", "web", "zeta"]);
        assert_eq!(g.upstream("web"), vec!["calc", "api"]);
        assert_eq!(g.downstream("calc"), vec!["api", "web"]);
        assert_eq!(g.depends_on("web"), vec!["calc", "api"]);
        assert!(g.upstream("calc").is_empty());
        assert!(g.cycles().is_empty() && g.unknown().is_empty());
        assert_eq!(g.rank("web"), Some(3));
    }

    #[test]
    fn reports_unknown_slugs() {
        let g = graph(&[("a", &["ghost", "b", "b"]), ("b", &[])]);
        assert_eq!(
            g.unknown(),
            &[UnknownDep {
                sdd: "a".into(),
                slug: "ghost".into()
            }]
        );
        assert_eq!(g.depends_on("a"), vec!["b"]);
        assert_eq!(g.order(), vec!["b", "a"]);
    }

    #[test]
    fn reports_each_cycle_as_its_closing_path() {
        let g = graph(&[
            ("curate-pool", &["eval-schema-gen"]),
            ("eval-schema-gen", &["curate-pool"]),
            ("web", &["curate-pool"]),
            ("self", &["self"]),
            ("x", &["y"]),
            ("y", &["z"]),
            ("z", &["x", "y"]),
            ("base", &[]),
        ]);
        let paths: Vec<String> = g.cycles().iter().map(|c| c.to_string()).collect();
        assert_eq!(
            paths,
            vec![
                "curate-pool → eval-schema-gen → curate-pool",
                "self → self",
                "x → y → z → x"
            ]
        );
        assert_eq!(g.cycles()[2].members, vec!["x", "y", "z"]);
        assert_eq!(g.cycles_of("web").len(), 0);
        assert_eq!(g.cycles_of("y").len(), 1);
        // every node is placed: the ones on or behind cycles last, by slug
        assert_eq!(
            g.order(),
            vec![
                "base",
                "curate-pool",
                "eval-schema-gen",
                "self",
                "web",
                "x",
                "y",
                "z"
            ]
        );
        assert_eq!(g.upstream("web"), vec!["curate-pool", "eval-schema-gen"]);
        assert!(g.upstream("self").is_empty());
    }
}
