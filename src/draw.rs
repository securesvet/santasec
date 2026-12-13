use petgraph::{algo::maximum_matching, graph::UnGraph};
use rand::seq::SliceRandom;
use std::collections::{BTreeMap, BTreeSet};

pub type Id = u32;
pub type Pairs = BTreeMap<Id, Id>;

pub fn allowed(rules: &[(Id, Id)], from: Id, to: Id) -> bool {
    from != to && !rules.contains(&(from, to))
}

pub fn mutual_pairs(ids: &[Id], rules: &[(Id, Id)], locks: &Pairs) -> Option<Pairs> {
    if ids.len() < 2 || !ids.len().is_multiple_of(2) {
        return None;
    }
    let blocked: BTreeSet<_> = rules.iter().copied().collect();
    let compatible = |a, b| a != b && !blocked.contains(&(a, b)) && !blocked.contains(&(b, a));
    let mut pairs = Pairs::new();
    for (&a, &b) in locks {
        if !ids.contains(&a)
            || !ids.contains(&b)
            || !compatible(a, b)
            || pairs.insert(a, b).is_some_and(|other| other != b)
            || pairs.insert(b, a).is_some_and(|other| other != a)
        {
            return None;
        }
    }
    let mut free: Vec<_> = ids
        .iter()
        .copied()
        .filter(|id| !pairs.contains_key(id))
        .collect();
    free.shuffle(&mut rand::rng());
    let mut graph = UnGraph::new_undirected();
    let nodes: Vec<_> = free.into_iter().map(|id| graph.add_node(id)).collect();
    for (index, &a) in nodes.iter().enumerate() {
        for &b in &nodes[index + 1..] {
            if compatible(graph[a], graph[b]) {
                graph.add_edge(a, b, ());
            }
        }
    }
    let matching = maximum_matching(&graph);
    if !matching.is_perfect() {
        return None;
    }
    for (a, b) in matching.edges() {
        pairs.insert(graph[a], graph[b]);
        pairs.insert(graph[b], graph[a]);
    }
    Some(pairs)
}

fn closes_early(pairs: &Pairs, count: usize) -> bool {
    let mut visited = BTreeSet::new();
    for &start in pairs.keys() {
        let mut current = start;
        let mut path = BTreeSet::new();
        while let Some(&next) = pairs.get(&current) {
            if visited.contains(&current) {
                break;
            }
            if !path.insert(current) {
                return path.len() < count;
            }
            current = next;
        }
        visited.extend(path);
    }
    false
}

fn augment(
    giver: Id,
    candidates: &BTreeMap<Id, Vec<Id>>,
    matches: &mut Pairs,
    seen: &mut BTreeSet<Id>,
) -> bool {
    for &receiver in &candidates[&giver] {
        if seen.insert(receiver)
            && matches
                .get(&receiver)
                .copied()
                .is_none_or(|other| augment(other, candidates, matches, seen))
        {
            matches.insert(receiver, giver);
            return true;
        }
    }
    false
}

struct Circle<'a> {
    free: &'a [Id],
    candidates: &'a BTreeMap<Id, Vec<Id>>,
    count: usize,
    attempts: usize,
}

impl Circle<'_> {
    fn assign(&mut self, index: usize, pairs: &mut Pairs, taken: &mut BTreeSet<Id>) -> bool {
        if index == self.free.len() {
            return true;
        }
        self.attempts += 1;
        if self.attempts > 40_000 {
            return false;
        }
        let giver = self.free[index];
        for &receiver in &self.candidates[&giver] {
            if !taken.insert(receiver) {
                continue;
            }
            pairs.insert(giver, receiver);
            if !closes_early(pairs, self.count) && self.assign(index + 1, pairs, taken) {
                return true;
            }
            pairs.remove(&giver);
            taken.remove(&receiver);
            if self.attempts > 40_000 {
                break;
            }
        }
        false
    }
}

pub fn distribute(ids: &[Id], rules: &[(Id, Id)], circle: bool, locks: &Pairs) -> Option<Pairs> {
    let mut pairs = locks.clone();
    let mut taken: BTreeSet<_> = pairs.values().copied().collect();
    if ids.len() < 2
        || taken.len() != pairs.len()
        || pairs
            .iter()
            .any(|(&a, &b)| !ids.contains(&a) || !ids.contains(&b) || !allowed(rules, a, b))
    {
        return None;
    }

    let mut rng = rand::rng();
    let mut free: Vec<_> = ids
        .iter()
        .copied()
        .filter(|id| !pairs.contains_key(id))
        .collect();
    free.shuffle(&mut rng);
    let blocked: BTreeSet<_> = rules.iter().copied().collect();
    let candidates: BTreeMap<_, _> = free
        .iter()
        .map(|&giver| {
            let mut list: Vec<_> = ids
                .iter()
                .copied()
                .filter(|&receiver| {
                    giver != receiver
                        && !blocked.contains(&(giver, receiver))
                        && !taken.contains(&receiver)
                })
                .collect();
            list.shuffle(&mut rng);
            (giver, list)
        })
        .collect();
    free.sort_by_key(|giver| candidates[giver].len());

    if circle {
        let mut search = Circle {
            free: &free,
            candidates: &candidates,
            count: ids.len(),
            attempts: 0,
        };
        return (!closes_early(&pairs, ids.len()) && search.assign(0, &mut pairs, &mut taken))
            .then_some(pairs);
    }

    let mut matched = Pairs::new();
    if !free
        .iter()
        .all(|&id| augment(id, &candidates, &mut matched, &mut BTreeSet::new()))
    {
        return None;
    }
    pairs.extend(
        matched
            .into_iter()
            .map(|(receiver, giver)| (giver, receiver)),
    );
    Some(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honors_exclusions_and_manual_assignments() {
        let ids = [1, 2, 3, 4];
        let rules = [(1, 2), (3, 4)];
        let pins = Pairs::from([(1, 3)]);
        for circle in [false, true] {
            let pairs = distribute(&ids, &rules, circle, &pins).unwrap();
            assert_eq!(pairs[&1], 3);
            assert_eq!(
                pairs.values().copied().collect::<BTreeSet<_>>(),
                BTreeSet::from(ids)
            );
            assert!(pairs.iter().all(|(&a, &b)| allowed(&rules, a, b)));
            if circle {
                assert!(!closes_early(&pairs, ids.len()));
            }
        }
    }

    #[test]
    fn impossible_draw_returns_none() {
        assert!(distribute(&[1, 2, 3], &[(1, 2), (1, 3)], false, &Pairs::new()).is_none());
        assert!(distribute(&[1, 2, 3, 4], &[], true, &Pairs::from([(1, 2), (2, 1)])).is_none());
    }

    #[test]
    fn mutual_pairs_complete_pins_and_honor_both_directions() {
        let ids = [1, 2, 3, 4, 5, 6];
        let rules = [(4, 3), (3, 5)];
        let pairs = mutual_pairs(&ids, &rules, &Pairs::from([(1, 2)])).unwrap();
        assert_eq!(
            pairs,
            Pairs::from([(1, 2), (2, 1), (3, 6), (4, 5), (5, 4), (6, 3)])
        );
        assert!(mutual_pairs(&ids, &rules, &Pairs::from([(1, 2), (2, 3)])).is_none());
        assert!(mutual_pairs(&ids, &rules, &Pairs::from([(3, 4)])).is_none());
        assert!(mutual_pairs(&ids[..5], &rules, &Pairs::new()).is_none());
        assert_eq!(
            mutual_pairs(&ids[..2], &[], &Pairs::from([(1, 2)]))
                .unwrap()
                .len(),
            2
        );
    }
}
