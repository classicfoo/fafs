use crate::config::SearchType;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct SearchResult {
    pub name: String,
    pub path: PathBuf,
    pub is_folder: bool,
    pub modified: SystemTime,
}

pub fn scan(
    roots: &[PathBuf],
    query: &str,
    search_type: SearchType,
    generation: u64,
    latest_generation: &AtomicU64,
) -> Result<Vec<SearchResult>, String> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }

    let existing_roots: Vec<&Path> = roots
        .iter()
        .filter(|root| root.is_dir())
        .map(PathBuf::as_path)
        .collect();
    if existing_roots.is_empty() {
        let paths = roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "None of the enabled search directories exist: {paths}"
        ));
    }
    let overlapping_roots = existing_roots.iter().enumerate().any(|(index, root)| {
        existing_roots
            .iter()
            .skip(index + 1)
            .any(|other| root.starts_with(other) || other.starts_with(root))
    });

    let keywords: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut results = Vec::new();
    let mut visited = HashSet::new();

    for root in existing_roots {
        for entry in WalkDir::new(root).min_depth(1).follow_links(false) {
            if latest_generation.load(Ordering::Relaxed) != generation {
                return Ok(Vec::new());
            }

            let Ok(entry) = entry else {
                continue;
            };
            if overlapping_roots && !visited.insert(entry.path().to_path_buf()) {
                continue;
            }
            let is_folder = entry.file_type().is_dir();
            if search_type == SearchType::Folders && !is_folder {
                continue;
            }
            if search_type == SearchType::Files && is_folder {
                continue;
            }

            let name = entry.file_name().to_string_lossy().into_owned();
            let lowered = name.to_lowercase();
            if !keywords.iter().all(|keyword| lowered.contains(keyword)) {
                continue;
            }

            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            results.push(SearchResult {
                name,
                path: entry.into_path(),
                is_folder,
                modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            });
        }
    }

    results.sort_by(|left, right| {
        right
            .modified
            .cmp(&left.modified)
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(results)
}

pub fn next_generation(generation: &Arc<AtomicU64>) -> u64 {
    generation.fetch_add(1, Ordering::AcqRel) + 1
}
