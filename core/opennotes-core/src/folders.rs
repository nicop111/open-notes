//! Helpers for the folder tree (folders nest via `parentId`).

use std::collections::{HashMap, HashSet, VecDeque};

/// `root_id` and the ids of all folders nested below it, breadth first. `parents` lists
/// `(folder id, parent id)` pairs; cycles (which should never exist) are tolerated.
pub fn folder_subtree(root_id: &str, parents: &[(String, Option<String>)]) -> Vec<String> {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for (id, parent) in parents {
        if let Some(parent) = parent {
            children
                .entry(parent.as_str())
                .or_default()
                .push(id.as_str());
        }
    }
    let mut result = vec![root_id.to_owned()];
    let mut seen: HashSet<&str> = HashSet::from([root_id]);
    let mut queue = VecDeque::from([root_id]);
    while let Some(current) = queue.pop_front() {
        for &child in children.get(current).map(Vec::as_slice).unwrap_or_default() {
            if seen.insert(child) {
                result.push(child.to_owned());
                queue.push_back(child);
            }
        }
    }
    result
}

/// Folder ids from the top level down to `folder_id` (inclusive). With `below` set, the path
/// starts just under that folder: the path of C below A in A / B / C is [B, C].
pub fn folder_path(
    folder_id: &str,
    parents: &[(String, Option<String>)],
    below: Option<&str>,
) -> Vec<String> {
    let parent_of: HashMap<&str, Option<&str>> = parents
        .iter()
        .map(|(id, p)| (id.as_str(), p.as_deref()))
        .collect();
    let mut path = Vec::new();
    let mut seen = HashSet::new();
    let mut current = Some(folder_id);
    while let Some(id) = current {
        if Some(id) == below || !seen.insert(id) {
            break;
        }
        path.push(id.to_owned());
        current = parent_of.get(id).copied().flatten();
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Vec<(String, Option<String>)> {
        [
            ("work", None),
            ("projects", Some("work")),
            ("alpha", Some("projects")),
            ("meetings", Some("work")),
            ("home", None),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.map(str::to_owned)))
        .collect()
    }

    #[test]
    fn subtree_and_path() {
        assert_eq!(
            folder_subtree("work", &tree()),
            vec!["work", "projects", "meetings", "alpha"]
        );
        assert_eq!(folder_subtree("home", &tree()), vec!["home"]);
        assert_eq!(
            folder_path("alpha", &tree(), None),
            vec!["work", "projects", "alpha"]
        );
        assert_eq!(
            folder_path("alpha", &tree(), Some("work")),
            vec!["projects", "alpha"]
        );
        let cyclic = vec![
            ("a".to_owned(), Some("b".to_owned())),
            ("b".to_owned(), Some("a".to_owned())),
        ];
        assert_eq!(folder_path("a", &cyclic, None), vec!["b", "a"]);
        assert_eq!(folder_subtree("a", &cyclic), vec!["a", "b"]);
    }
}
