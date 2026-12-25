use super::transformer::{State, Transformer};

const BEAMS: usize = 4;
const LONGEST: usize = 128;

struct Beam {
    words: Vec<usize>,
    score: f32,
    state: State,
}

#[derive(Clone, Copy)]
struct Choice {
    beam: usize,
    word: usize,
    score: f32,
}

fn best_first(choices: &mut [Choice]) {
    choices.sort_by(|a, b| b.score.total_cmp(&a.score));
}

fn choices(beam: usize, score: f32, weights: &[f32]) -> Vec<Choice> {
    let largest = weights.iter().copied().fold(f32::MIN, f32::max);
    let whole = weights.iter().map(|weight| (weight - largest).exp()).sum::<f32>().ln() + largest;
    let mut best: Vec<Choice> = Vec::with_capacity(BEAMS * 2 + 1);
    for (word, weight) in weights.iter().enumerate() {
        let is_full = best.len() == BEAMS * 2;
        let score = score + weight - whole;
        if is_full && best.last().is_some_and(|last| last.score >= score) {
            continue;
        }
        let at = best.partition_point(|other| other.score >= score);
        best.insert(at, Choice { beam, word, score });
        best.truncate(BEAMS * 2);
    }
    best
}

/// As CTranslate2 searches: a line that ends gives its beam to the next choice down, and the search
/// is over once as many lines have ended as there are beams.
pub fn best(model: &Transformer, source: &[usize], start: usize, end: usize) -> Vec<usize> {
    let source = model.source(source);
    let mut beams = vec![Beam {
        words: Vec::new(),
        score: 0.0,
        state: model.start(),
    }];
    let mut ended: Vec<(f32, Vec<usize>)> = Vec::new();
    for at in 0..LONGEST {
        let mut found: Vec<Choice> = Vec::with_capacity(BEAMS * BEAMS * 2);
        for (place, beam) in beams.iter_mut().enumerate() {
            let last = beam.words.last().copied().unwrap_or(start);
            let mut weights = model.next(&source, &mut beam.state, last, at);
            if at == 0 {
                weights[end] = f32::NEG_INFINITY;
            }
            found.extend(choices(place, beam.score, &weights));
        }
        best_first(&mut found);
        found.truncate(BEAMS * 2);
        let (first, spare) = found.split_at(BEAMS.min(found.len()));
        let mut spare = spare.iter().filter(|choice| choice.word != end);
        let mut going_on: Vec<Choice> = Vec::with_capacity(BEAMS);
        for choice in first {
            if choice.word != end && at + 1 < LONGEST {
                going_on.push(*choice);
                continue;
            }
            let mut words = beams[choice.beam].words.clone();
            words.extend((choice.word != end).then_some(choice.word));
            let length = words.len() + usize::from(choice.word == end);
            ended.push((choice.score / length as f32, words));
            going_on.extend(spare.next());
        }
        if ended.len() >= BEAMS {
            break;
        }
        beams = going_on
            .into_iter()
            .map(|choice| {
                let before = &beams[choice.beam];
                Beam {
                    words: before.words.iter().copied().chain([choice.word]).collect(),
                    score: choice.score,
                    state: before.state.clone(),
                }
            })
            .collect();
    }
    let best = ended.into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
    best.map_or_else(Vec::new, |(_, words)| words)
}
