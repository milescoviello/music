use super::*;

pub(super) struct Fft {
    pub(super) window: Vec<f32>,
    pub(super) real: Vec<f32>,
    pub(super) imaginary: Vec<f32>,
    pub(super) cosines: Vec<f32>,
    pub(super) sines: Vec<f32>,
    pub(super) reversed: Vec<usize>,
}

impl Fft {
    pub(super) fn new() -> Fft {
        let size = spectrum::FFT_SIZE;
        let bits = (size as f64).log2() as usize;
        Fft {
            window: (0..size)
                .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
                .collect(),
            real: vec![0.0; size],
            imaginary: vec![0.0; size],
            cosines: (0..size / 2)
                .map(|i| (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos())
                .collect(),
            sines: (0..size / 2)
                .map(|i| -(2.0 * std::f32::consts::PI * i as f32 / size as f32).sin())
                .collect(),
            reversed: (0..size)
                .map(|index| {
                    let mut value = 0;
                    for bit in 0..bits {
                        if index & (1 << bit) != 0 {
                            value |= 1 << (bits - 1 - bit);
                        }
                    }
                    value
                })
                .collect(),
        }
    }

    pub(super) fn magnitudes(&mut self, samples: &[f32], output: &mut [f32]) {
        let size = spectrum::FFT_SIZE;
        if samples.len() < size || output.len() != size / 2 {
            return;
        }
        let base = samples.len() - size;
        let mean = samples[base..].iter().sum::<f32>() / size as f32;
        for index in 0..size {
            self.real[self.reversed[index]] = (samples[base + index] - mean) * self.window[index];
            self.imaginary[self.reversed[index]] = 0.0;
        }
        let mut length = 2;
        while length <= size {
            let stride = size / length;
            for start in (0..size).step_by(length) {
                for offset in 0..length / 2 {
                    let wr = self.cosines[offset * stride];
                    let wi = self.sines[offset * stride];
                    let even = start + offset;
                    let odd = even + length / 2;
                    let tr = self.real[odd] * wr - self.imaginary[odd] * wi;
                    let ti = self.real[odd] * wi + self.imaginary[odd] * wr;
                    self.real[odd] = self.real[even] - tr;
                    self.imaginary[odd] = self.imaginary[even] - ti;
                    self.real[even] += tr;
                    self.imaginary[even] += ti;
                }
            }
            length *= 2;
        }
        let scale = 2.0 / size as f32;
        for bin in 0..size / 2 {
            output[bin] = (self.real[bin] * self.real[bin] + self.imaginary[bin] * self.imaginary[bin]).sqrt() * scale;
        }
        output[0] = 0.0;
    }
}

pub(super) struct Feed {
    pub(super) buffer: Arc<Mutex<SampleBuffer>>,
    pub(super) fft: Fft,
    pub(super) samples: Vec<f32>,
    pub(super) magnitudes: Vec<f32>,
    pub(super) bands: Vec<f32>,
    pub(super) host: HostState,
    pub(super) crossfade: Crossfade,
    pub(super) data: VisualizerData,
    pub(super) palette: Vec<u8>,
    pub(super) loudness: Vec<f32>,
    pub(super) crossfade_value: f32,
    pub(super) progress: f32,
}

impl Feed {
    pub(super) fn new(buffer: Arc<Mutex<SampleBuffer>>) -> Feed {
        Feed {
            buffer,
            fft: Fft::new(),
            samples: vec![0.0; sample_buffer::CAPACITY],
            magnitudes: vec![0.0; spectrum::BIN_COUNT],
            bands: vec![0.0; spectrum::BAND_COUNT],
            host: HostState::default(),
            crossfade: Crossfade::default(),
            data: VisualizerData::default(),
            palette: vec![0; music_player::palette::SIZE * 2 * 4],
            loudness: vec![0.0; viz::LOUDNESS_TEXELS * 2],
            crossfade_value: 1.0,
            progress: 0.0,
        }
    }

    pub(super) fn select(&mut self, data: &VisualizerData) {
        if *data == self.data {
            return;
        }
        self.data = data.clone();
        self.host.select(data);
    }

    pub(super) fn set_palette(&mut self, colours: &[(f64, f64, f64)]) {
        if colours.len() != music_player::palette::SIZE {
            return;
        }
        let row = music_player::palette::SIZE * 4;
        for index in 0..row {
            self.palette[row + index] = self.palette[index];
        }
        for (index, c) in colours.iter().enumerate() {
            self.palette[index * 4] = c.0.clamp(0.0, 255.0) as u8;
            self.palette[index * 4 + 1] = c.1.clamp(0.0, 255.0) as u8;
            self.palette[index * 4 + 2] = c.2.clamp(0.0, 255.0) as u8;
            self.palette[index * 4 + 3] = 0;
        }
        self.crossfade.start();
    }

    pub(super) fn set_loudness(&mut self, texels: &[f32]) {
        let row = viz::LOUDNESS_TEXELS;
        if texels.len() != row {
            return;
        }
        for index in 0..row {
            self.loudness[row + index] = self.loudness[index];
            self.loudness[index] = texels[index];
        }
        self.crossfade.start();
    }

    pub(super) fn tick(&mut self, playing: bool, elapsed: f64, duration: f64) {
        if self.data.wants_spectrum() {
            let (rate, afar) = {
                let mut buffer = self.buffer.lock().unwrap();
                if playing {
                    buffer.snapshot(&mut self.samples);
                }
                (buffer.sample_rate, buffer.watch())
            };
            if playing {
                self.fft.magnitudes(&self.samples, &mut self.magnitudes);
            } else {
                self.magnitudes.iter_mut().for_each(|m| *m = 0.0);
            }
            match afar.filter(|_| playing) {
                Some(frame) => self.bands.copy_from_slice(&frame.bands),
                None => spectrum::bands(&self.magnitudes, rate as i32, &mut self.bands),
            }
            let (bands, data) = (self.bands.clone(), self.data.clone());
            self.host.tick(&bands, &data);
        }
        self.progress = if duration > 0.0 {
            (elapsed / duration * 100.0).round() as f32
        } else {
            0.0
        };
        self.crossfade.advance();
        self.crossfade_value = self.crossfade.value();
    }
}
