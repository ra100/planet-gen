//! EXR encoding for the browser build, where the native OpenEXR writer is not
//! available. Same scanline interface, ZIP compression and FLOAT channels, but
//! the image is kept in memory until it is finished.

use exr::prelude::{
    AnyChannel, AnyChannels, Encoding, FlatSamples, Image, Layer, LayerAttributes, SmallVec,
    WritableImage as _,
};
use std::io::Cursor;

pub struct MemoryExrWriter {
    width: usize,
    height: usize,
    next_row: usize,
    channels: Vec<(String, Vec<f32>)>,
}

impl MemoryExrWriter {
    pub fn create(width: u32, height: u32, channels: &[&str]) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("EXR dimensions must be positive".into());
        }
        if channels.is_empty() || channels.iter().any(|name| name.is_empty()) {
            return Err("EXR requires at least one channel, all of them named".into());
        }
        if (1..channels.len()).any(|index| channels[..index].contains(&channels[index])) {
            return Err("EXR channel names must be unique".into());
        }
        let (width, height) = (width as usize, height as usize);
        let samples = width
            .checked_mul(height)
            .ok_or("EXR image size overflows usize")?;
        Ok(Self {
            width,
            height,
            next_row: 0,
            channels: channels
                .iter()
                .map(|&name| (name.to_owned(), Vec::with_capacity(samples)))
                .collect(),
        })
    }

    /// Appends one row of interleaved samples, in the declared channel order.
    pub fn write_scanline(&mut self, pixels: &[f32]) -> Result<(), String> {
        let count = self.channels.len();
        if pixels.len() != self.width * count {
            return Err("EXR scanline has an unexpected channel count".into());
        }
        if self.next_row == self.height {
            return Err("all declared EXR scanlines were already written".into());
        }
        for (index, (_, samples)) in self.channels.iter_mut().enumerate() {
            samples.extend(pixels.iter().skip(index).step_by(count));
        }
        self.next_row += 1;
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub fn is_complete(&self) -> bool {
        self.next_row == self.height
    }

    /// Encodes the image into the bytes of an EXR file.
    pub fn finish(self) -> Result<Vec<u8>, String> {
        if self.next_row != self.height {
            return Err("cannot publish EXR before all declared scanlines are written".into());
        }
        let channels: SmallVec<[AnyChannel<FlatSamples>; 4]> = self
            .channels
            .into_iter()
            .map(|(name, samples)| AnyChannel::new(name.as_str(), FlatSamples::F32(samples)))
            .collect();
        let layer = Layer::new(
            (self.width, self.height),
            LayerAttributes::default(),
            Encoding::SMALL_LOSSLESS,
            AnyChannels::sort(channels),
        );
        let mut bytes = Vec::new();
        Image::from_layer(layer)
            .write()
            // Browsers cannot start the worker threads.
            .non_parallel()
            .to_buffered(Cursor::new(&mut bytes))
            .map_err(|error| format!("failed to encode EXR: {error}"))?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exr::prelude::{ReadChannels as _, ReadLayers as _};

    #[test]
    fn scanlines_round_trip_with_named_channels() {
        let mut writer = MemoryExrWriter::create(3, 2, &["Y", "height_km"]).unwrap();
        writer
            .write_scanline(&[0.0, 10.0, 1.5, 11.0, 2.0, 12.0])
            .unwrap();
        assert!(writer.write_scanline(&[0.0; 5]).is_err());
        writer
            .write_scanline(&[3.0, 13.0, 4.0, 14.0, 1.0e-7, 15.0])
            .unwrap();
        assert!(writer.write_scanline(&[0.0; 6]).is_err());
        let bytes = writer.finish().unwrap();

        let image = exr::prelude::read()
            .no_deep_data()
            .largest_resolution_level()
            .all_channels()
            .first_valid_layer()
            .all_attributes()
            .from_buffered(Cursor::new(bytes))
            .unwrap();
        let layer = image.layer_data;
        assert_eq!(layer.size, exr::prelude::Vec2(3, 2));
        assert_eq!(
            layer.encoding.compression,
            exr::prelude::Compression::ZIP16,
            "matches the desktop writer"
        );
        let samples = |name: &str| -> Vec<f32> {
            layer
                .channel_data
                .list
                .iter()
                .find(|channel| channel.name.to_string() == name)
                .unwrap()
                .sample_data
                .values_as_f32()
                .collect()
        };
        assert_eq!(samples("Y"), [0.0, 1.5, 2.0, 3.0, 4.0, 1.0e-7]);
        assert_eq!(samples("height_km"), [10.0, 11.0, 12.0, 13.0, 14.0, 15.0]);
    }

    #[test]
    fn unfinished_images_and_bad_channels_are_rejected() {
        assert!(MemoryExrWriter::create(0, 1, &["Y"]).is_err());
        assert!(MemoryExrWriter::create(1, 1, &[]).is_err());
        assert!(MemoryExrWriter::create(1, 1, &["Y", "Y"]).is_err());
        assert!(
            MemoryExrWriter::create(1, 1, &["Y"])
                .unwrap()
                .finish()
                .is_err()
        );
    }
}
