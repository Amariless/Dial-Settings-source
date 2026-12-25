//! Moving a setting up or down within its page.

use dial_core::Ref;
use dial_core::nav::Page;

/// The new order of every setting of the page, and the new heading of the
/// ones that change section. None if it can't move further.
pub fn moved(page: &Page, r: &Ref, by: i32) -> Option<Vec<(Ref, i32, Option<String>)>> {
    // A setting moves together with the ones that depend on it.
    let mut secs: Vec<(Option<String>, Vec<(Ref, u8)>)> = page
        .sections
        .iter()
        .map(|s| {
            (
                s.title.clone(),
                s.items.iter().map(|i| (i.at.clone(), i.depth)).collect(),
            )
        })
        .collect();
    let (si, at) = secs
        .iter()
        .enumerate()
        .find_map(|(i, s)| Some((i, s.1.iter().position(|x| x.0 == *r)?)))?;
    let items = &secs[si].1;
    let depth = items[at].1;
    let end_of = |i: usize| i + 1 + items[i + 1..].iter().take_while(|x| x.1 > depth).count();
    let end = end_of(at);
    let mut section = None;
    if by < 0 {
        // The previous sibling, if it isn't the parent.
        let prev = items[..at]
            .iter()
            .rposition(|x| x.1 <= depth)
            .filter(|p| items[*p].1 == depth);
        match prev {
            Some(p) => secs[si].1[p..end].rotate_left(at - p),
            None if depth == 0 && si > 0 => {
                let block: Vec<_> = secs[si].1.drain(at..end).collect();
                section = secs[si - 1].0.clone().or(Some(String::new()));
                secs[si - 1].1.extend(block);
            }
            None => return None,
        }
    } else {
        match items.get(end).filter(|x| x.1 == depth) {
            Some(_) => {
                let next = end_of(end);
                secs[si].1[at..next].rotate_left(end - at);
            }
            None if depth == 0 && si + 1 < secs.len() => {
                let block: Vec<_> = secs[si].1.drain(at..end).collect();
                section = secs[si + 1].0.clone().or(Some(String::new()));
                secs[si + 1].1.splice(0..0, block);
            }
            None => return None,
        }
    }
    let all = secs.into_iter().flat_map(|s| s.1).enumerate();
    Some(
        all.map(|(n, (at, _))| {
            let sec = if at == *r { section.clone() } else { None };
            (at, n as i32 + 1, sec)
        })
        .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dial_core::nav::{Item, Section};

    fn page() -> Page {
        let item = |id: &str, depth| Item {
            at: Ref::new("a", id),
            depth,
        };
        Page {
            title: "P".into(),
            sections: vec![
                Section {
                    title: None,
                    items: vec![item("1", 0), item("1a", 1), item("1b", 1), item("2", 0)],
                },
                Section {
                    title: Some("S".into()),
                    items: vec![item("3", 0)],
                },
            ],
        }
    }

    fn order(id: &str, by: i32) -> Option<String> {
        let v = moved(&page(), &Ref::new("a", id), by)?;
        Some(v.iter().map(|x| x.0.setting.clone()).collect::<Vec<_>>().join(" "))
    }

    #[test]
    fn moves_with_its_children() {
        assert_eq!(order("1", 1).unwrap(), "2 1 1a 1b 3");
        assert_eq!(order("2", -1).unwrap(), "2 1 1a 1b 3");
        assert_eq!(order("1b", -1).unwrap(), "1 1b 1a 2 3");
        assert_eq!(order("1a", -1), None);
        assert_eq!(order("1", -1), None);
        assert_eq!(order("3", 1), None);
    }

    #[test]
    fn crosses_sections() {
        let v = moved(&page(), &Ref::new("a", "2"), 1).unwrap();
        assert!(v.contains(&(Ref::new("a", "2"), 4, Some("S".into()))));
        let v = moved(&page(), &Ref::new("a", "3"), -1).unwrap();
        assert!(v.contains(&(Ref::new("a", "3"), 5, Some("".into()))));
    }
}
