use super::*;

const WIDTH: usize = 8;
const WIDE: usize = 16;
const PLACES: usize = 130;
const WORDS: [&str; 12] = [
    UNKNOWN, START, END, "▁a", "▁b", "▁c", "▁d", "▁e", "▁f", "▁g", "▁h", "▁i",
];

struct Made {
    seed: u64,
    count: u64,
    variables: Vec<u8>,
}

impl Made {
    fn value(&self, at: usize) -> f64 {
        let mixed = (at as u64 * 7919 + self.count * 104_729 + self.seed) * 2_654_435_761 % (1 << 32);
        mixed as f64 / (1_u64 << 32) as f64 * 2.0 - 1.0
    }

    fn name(out: &mut Vec<u8>, name: &str) {
        out.extend((name.len() as u16 + 1).to_le_bytes());
        out.extend(name.as_bytes());
        out.push(0);
    }

    fn add(&mut self, name: &str, dimensions: &[usize], kind: u8, bytes: &[u8]) {
        Made::name(&mut self.variables, name);
        self.variables.push(dimensions.len() as u8);
        for size in dimensions {
            self.variables.extend((*size as u32).to_le_bytes());
        }
        self.variables.push(kind);
        self.variables.extend((bytes.len() as u32).to_le_bytes());
        self.variables.extend(bytes);
        self.count += 1;
    }

    fn floats(&mut self, name: &str, dimensions: &[usize], number: impl Fn(usize, f64) -> f64) {
        let count = dimensions.iter().product();
        let bytes: Vec<u8> = (0..count)
            .flat_map(|at| (number(at, self.value(at)) as f32).to_le_bytes())
            .collect();
        self.add(name, dimensions, 0, &bytes);
    }

    fn matrix(&mut self, name: &str, rows: usize, columns: usize) {
        let bytes: Vec<u8> = (0..rows * columns)
            .map(|at| (self.value(at) * 127.0).round_ties_even() as i8 as u8)
            .collect();
        self.add(name, &[rows, columns], 1, &bytes);
        self.floats(&format!("{name}_scale"), &[rows], |at, _| {
            127.0 / (0.5 + 0.1 * (at % 5) as f64)
        });
    }

    fn linear(&mut self, name: &str, rows: usize, columns: usize) {
        self.matrix(&format!("{name}/weight"), rows, columns);
        self.floats(&format!("{name}/bias"), &[rows], |_, value| 0.5 * value);
    }

    fn norm(&mut self, name: &str) {
        self.floats(&format!("{name}/layer_norm/gamma"), &[WIDTH], |_, value| {
            1.0 + 0.3 * value
        });
        self.floats(&format!("{name}/layer_norm/beta"), &[WIDTH], |_, value| 0.3 * value);
    }

    fn side(&mut self, side: &str, is_marian: bool) {
        let layer = format!("{side}/layer_0");
        self.linear(&format!("{layer}/self_attention/linear_0"), 3 * WIDTH, WIDTH);
        self.linear(&format!("{layer}/self_attention/linear_1"), WIDTH, WIDTH);
        self.norm(&format!("{layer}/self_attention"));
        if side == "decoder" {
            self.linear(&format!("{layer}/attention/linear_0"), WIDTH, WIDTH);
            self.linear(&format!("{layer}/attention/linear_1"), 2 * WIDTH, WIDTH);
            self.linear(&format!("{layer}/attention/linear_2"), WIDTH, WIDTH);
            self.norm(&format!("{layer}/attention"));
        }
        self.linear(&format!("{layer}/ffn/linear_0"), WIDE, WIDTH);
        self.linear(&format!("{layer}/ffn/linear_1"), WIDTH, WIDE);
        self.norm(&format!("{layer}/ffn"));
        if !is_marian {
            self.norm(side);
        }
        self.add(&format!("{side}/num_heads"), &[], 2, &[2, 0]);
        self.add(&format!("{side}/pre_norm"), &[], 1, &[u8::from(!is_marian)]);
        self.add(&format!("{side}/activation"), &[], 1, &[if is_marian { 2 } else { 0 }]);
        self.add(&format!("{side}/scale_embeddings"), &[], 1, &[1]);
    }

    fn model(seed: u64, is_marian: bool) -> Vec<u8> {
        let mut made = Made {
            seed,
            count: 0,
            variables: Vec::new(),
        };
        made.side("encoder", is_marian);
        made.side("decoder", is_marian);
        made.add("decoder/start_from_zero_embedding", &[], 1, &[u8::from(is_marian)]);
        made.matrix("decoder/embeddings/weight", WORDS.len(), WIDTH);
        made.floats("decoder/position_encodings/encodings", &[PLACES, WIDTH], |_, value| {
            value
        });
        made.floats("decoder/projection/bias", &[WORDS.len()], |at, value| {
            0.5 * value + if at == 2 { 0.5 } else { 0.0 }
        });
        let mut file = 6_u32.to_le_bytes().to_vec();
        Made::name(&mut file, "TransformerSpec");
        file.extend(7_u32.to_le_bytes());
        file.extend((made.count as u32).to_le_bytes());
        file.extend(made.variables);
        file.extend(2_u32.to_le_bytes());
        for alias in ["decoder/projection/weight", "encoder/embeddings_0/weight"] {
            Made::name(&mut file, alias);
            Made::name(&mut file, "decoder/embeddings/weight");
        }
        file
    }
}

fn answers(seed: u64, is_marian: bool) -> Vec<String> {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("model.bin"), Made::model(seed, is_marian)).unwrap();
    std::fs::write(
        folder.path().join("shared_vocabulary.json"),
        serde_json::json!(WORDS).to_string(),
    )
    .unwrap();
    let vocabulary = Vocabulary::read(folder.path()).unwrap();
    let model = Transformer::new(Weights::read(&folder.path().join("model.bin")).unwrap()).unwrap();
    let lines = ["a b c", "d e f g", "h", "i i a b", "c", "z a", "b d f h a c e g i"];
    lines
        .iter()
        .map(|line| {
            let mut source: Vec<usize> = line
                .split(' ')
                .map(|word| vocabulary.place(&format!("▁{word}")))
                .collect();
            source.extend(is_marian.then_some(2));
            let found = beam::best(&model, &source, 1, 2);
            found
                .iter()
                .map(|place| WORDS[*place])
                .collect::<String>()
                .replace(SPACE, " ")
        })
        .collect()
}

/// The answers are CTranslate2's own, to the same made-up models.
#[test]
fn both_kinds_of_model_answer_as_ctranslate2_does() {
    assert_eq!(
        answers(45, false),
        [
            " f b b b b b",
            " i i i i i i",
            " f i i i i i i i i i i i i i i i i i i",
            " g g g g g",
            " g g g g g g",
            " i i i i i i i i i",
            " f i i",
        ]
    );
    assert_eq!(
        answers(209, true),
        [
            " d d d d b b b b<s> f",
            " d b b b b b b b<s>",
            " d d d d b<s>",
            " b b b b b b<s><s><s>",
            " d d",
            " d d d d b b b b b b b<s> f",
            " d h f f f f f f",
        ]
    );
}

#[test]
fn a_vocabulary_without_the_unknown_word_has_it_last() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("shared_vocabulary.txt"),
        "<blank>\n<s>\n</s>\n▁hello\n",
    )
    .unwrap();
    let vocabulary = Vocabulary::read(folder.path()).unwrap();
    assert_eq!((vocabulary.place("▁hello"), vocabulary.place("nothing")), (3, 4));
    assert_eq!(vocabulary.text(&[3, 4, 3]), "hello hello");
}

fn field(key: u8, bytes: &[u8]) -> Vec<u8> {
    let mut field = vec![key << 3 | 2, bytes.len() as u8 & 0x7f | 0x80, (bytes.len() >> 7) as u8];
    field.extend(bytes);
    field
}

fn piece(text: &str, score: f32, kind: u8) -> Vec<u8> {
    let mut piece = field(1, text.as_bytes());
    piece.push(2 << 3 | 5);
    piece.extend(score.to_le_bytes());
    piece.extend([3 << 3, kind]);
    field(1, &piece)
}

#[test]
fn a_line_is_split_into_its_likeliest_pieces() {
    let mut units = [0_u32; 90];
    units[0] = 64 << 10;
    units[64 ^ usize::from(b'\t')] = u32::from(b'\t') | 1 << 8 | 16 << 10;
    units[64 ^ usize::from(b'\t') ^ 16] = 1 << 31;
    let mut rules = (units.len() as u32 * 4).to_le_bytes().to_vec();
    rules.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    rules.extend(b" \0");
    let model = [
        piece(UNKNOWN, 0.0, 2),
        piece("▁", -5.0, 1),
        piece("▁low", -2.0, 1),
        piece("▁lo", -2.5, 1),
        piece("w", -1.0, 1),
        piece("er", -1.5, 1),
        piece("low", -0.1, 3),
        field(3, &field(2, &rules)),
    ]
    .concat();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sentencepiece.model");
    std::fs::write(&path, model).unwrap();
    let pieces = Pieces::read(&path).unwrap();
    assert_eq!(pieces.split("  low\tlower "), ["▁low", "▁low", "er"]);
    assert_eq!(pieces.split("low xyz"), ["▁low", "▁", UNKNOWN]);
    assert!(pieces.split(" \t ").is_empty());
    std::fs::write(&path, b"nothing").unwrap();
    assert!(Pieces::read(&path).is_err());
}
