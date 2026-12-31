//! What the tests of this module are made of.

use super::{Contents, Held, Kept, Part, PartRole, Sum};

/// The sum whose every byte is `n`.
pub(super) fn sum(n: u8) -> Sum {
    format!("sha256:{}", format!("{n:02x}").repeat(32))
        .parse()
        .unwrap()
}

pub(super) fn part(role: PartRole, n: u8, size: Option<u64>) -> Part {
    Part {
        role,
        sum: Some(sum(n)),
        size,
        media_type: None,
        file: None,
    }
}

/// An image of `blobs` (sum and size), whose root has the sum `root` and one
/// byte.
pub(super) fn image(blobs: &[(u8, u64)], root: u8) -> Contents {
    let mut parts: Vec<Part> = blobs
        .iter()
        .map(|(n, size)| part(PartRole::Blob, *n, Some(*size)))
        .collect();
    parts.push(part(PartRole::Root, root, Some(1)));
    Contents {
        parts,
        platforms: vec![],
    }
}

fn of(package: &str, contents: Contents) -> Kept {
    Kept {
        held: Held {
            package: package.parse().unwrap(),
            sent_at: None,
            sent_by: None,
            url: None,
        },
        contents: Some(contents),
    }
}

pub(super) fn kept(package: &str, blobs: &[(u8, u64)], root: u8) -> Kept {
    of(package, image(blobs, root))
}

/// An image of one description a platform.
pub(super) fn kept_index(package: &str, platforms: &[u8], root: u8) -> Kept {
    let mut contents = image(&[], root);
    for n in platforms {
        contents
            .parts
            .insert(0, part(PartRole::Manifest, *n, Some(1)));
    }
    of(package, contents)
}

pub(super) fn kept_file(package: &str, n: u8, size: Option<u64>) -> Kept {
    let contents = Contents {
        parts: vec![part(PartRole::File, n, size)],
        platforms: vec![],
    };
    of(package, contents)
}
