use std::collections::HashMap;
use std::path::Path;

use crate::config::{Config, TAGS};
use crate::library::live;
use crate::numbers::rounded;
use crate::store::Store;

const DIMENSIONS: usize = TAGS.len();
const NODE_HEAD: usize = 12;
const NODE_BYTES: usize = NODE_HEAD + 4 * DIMENSIONS;
const NEAREST: usize = 10;
const SAMPLED: usize = 500;

type Vector = [f32; DIMENSIONS];

fn vector(bytes: &[u8]) -> Option<Vector> {
    let (numbers, _) = bytes.as_chunks::<4>();
    let numbers: Vec<f32> = numbers.iter().map(|number| f32::from_le_bytes(*number)).collect();
    numbers.try_into().ok()
}

fn unit(vector: Vector) -> Vector {
    let length = dot(&vector, &vector).sqrt().max(f32::MIN_POSITIVE);
    vector.map(|number| number / length)
}

fn dot(a: &Vector, b: &Vector) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn plex_vectors(folder: &Path) -> Result<HashMap<i64, Vector>, String> {
    let nodes = std::fs::read(folder.join("Track.tree")).map_err(|e| format!("{}: {e}", folder.display()))?;
    let read = || -> rusqlite::Result<Vec<(i64, usize)>> {
        live(&folder.join("Mapping.db"))?
            .prepare("select id, external_id from mappings where metadata_type = 10")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    };
    let places = read().map_err(|e| format!("{}: {e}", folder.display()))?;
    let vectors = places.into_iter().filter_map(|(id, place)| {
        let node = nodes.get(place * NODE_BYTES..(place + 1) * NODE_BYTES)?;
        Some((id, vector(&node[NODE_HEAD..])?))
    });
    Ok(vectors.collect())
}

fn plex_paths(database: &Path) -> rusqlite::Result<HashMap<i64, String>> {
    let query =
        "select mi.metadata_item_id, mp.file from media_parts mp join media_items mi on mp.media_item_id = mi.id";
    live(database)?
        .prepare(query)?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn nearest(vectors: &[Vector], to: usize) -> Vec<usize> {
    let mut near: Vec<(f32, usize)> = vectors
        .iter()
        .enumerate()
        .filter(|(at, _)| *at != to)
        .map(|(at, vector)| (dot(vector, &vectors[to]), at))
        .collect();
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    near.into_iter().take(NEAREST).map(|(_, at)| at).collect()
}

struct Agreement {
    mean: f64,
    median: f64,
    fifth_percentile: f64,
    lowest: f64,
    sampled: usize,
    neighbours: f64,
}

fn agreement(ours: Vec<Vector>, theirs: Vec<Vector>) -> Agreement {
    let ours: Vec<Vector> = ours.into_iter().map(unit).collect();
    let theirs: Vec<Vector> = theirs.into_iter().map(unit).collect();
    let mut closeness: Vec<f64> = ours.iter().zip(&theirs).map(|(a, b)| dot(a, b) as f64).collect();
    closeness.sort_by(f64::total_cmp);
    let count = ours.len();
    let sample: Vec<usize> = (0..count).step_by(count.div_ceil(SAMPLED).max(1)).collect();
    let shared: usize = sample
        .iter()
        .map(|&at| {
            let theirs = nearest(&theirs, at);
            nearest(&ours, at).iter().filter(|near| theirs.contains(near)).count()
        })
        .sum();
    Agreement {
        mean: closeness.iter().sum::<f64>() / count as f64,
        median: closeness[count / 2],
        fifth_percentile: closeness[count / 20],
        lowest: closeness[0],
        sampled: sample.len(),
        neighbours: shared as f64 / (sample.len() * NEAREST) as f64,
    }
}

pub struct Plex<'a> {
    pub database: &'a Path,
    pub analysis: Vec<&'a Path>,
    pub root: &'a str,
    pub local_root: &'a str,
}

pub fn compare(config: &Config, plex: &Plex) -> Result<(), String> {
    let paths = plex_paths(plex.database).map_err(|e| format!("{}: {e}", plex.database.display()))?;
    let mut theirs: HashMap<String, Vector> = HashMap::new();
    for folder in &plex.analysis {
        for (id, vector) in plex_vectors(folder)? {
            if let Some(rest) = paths.get(&id).and_then(|path| path.strip_prefix(plex.root)) {
                theirs.insert(format!("{}{rest}", plex.local_root), vector);
            }
        }
    }
    let store = Store::open(&config.database()).map_err(|e| e.to_string())?;
    let ours = store.vectors_by_path().map_err(|e| e.to_string())?;
    let all = ours.len();
    let shared = ours.into_iter().filter_map(|(path, stored)| {
        let theirs = theirs.get(&path)?;
        Some((vector(&stored)?, *theirs))
    });
    let (a, b): (Vec<Vector>, Vec<Vector>) = shared.unzip();
    println!("ours {all}, Plex {}, both {}", theirs.len(), a.len());
    if a.is_empty() {
        return Ok(());
    }
    let found = agreement(a, b);
    let of = |number: f64| rounded(number, 5);
    println!(
        "vector cosine: mean {}, median {}, 5th percentile {}, lowest {}",
        of(found.mean),
        of(found.median),
        of(found.fifth_percentile),
        of(found.lowest)
    );
    println!(
        "nearest {NEAREST} shared over {} tracks: {}",
        found.sampled,
        rounded(found.neighbours, 3)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(at: usize, pace: f32) -> Vector {
        std::array::from_fn(|place| 1.0 + ((at * at + place * 7) as f32 * pace).sin())
    }

    #[test]
    fn the_same_space_agrees_and_another_does_not() {
        let ours: Vec<Vector> = (0..40).map(|at| wave(at, 0.37)).collect();
        let louder = ours.iter().map(|vector| vector.map(|number| number * 4.0)).collect();
        let same = agreement(ours.clone(), louder);
        assert!(same.lowest > 0.9999 && same.sampled == 40);
        assert_eq!(same.neighbours, 1.0);
        let other = agreement(ours, (0..40).map(|at| wave(at + 3, 0.91)).collect());
        assert!(other.median < 0.9 && other.neighbours < 0.5, "{}", other.neighbours);
    }

    #[test]
    fn plexs_vectors_are_read_from_its_tree() {
        let folder = tempfile::tempdir().unwrap();
        let mut nodes = vec![0; NODE_BYTES];
        nodes.extend([9; NODE_HEAD]);
        nodes.extend(wave(3, 0.25).iter().flat_map(|number| number.to_le_bytes()));
        std::fs::write(folder.path().join("Track.tree"), nodes).unwrap();
        let mapping = rusqlite::Connection::open(folder.path().join("Mapping.db")).unwrap();
        mapping
            .execute_batch(
                "create table mappings (id int, external_id int, metadata_type int);
                 insert into mappings values (77, 1, 10), (78, 9, 10), (79, 0, 9);",
            )
            .unwrap();
        let vectors = plex_vectors(folder.path()).unwrap();
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[&77], wave(3, 0.25));
    }
}
