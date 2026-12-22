use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;

use crate::core::voxel::VoxelGrid;

// Dense Sponge block data can be much larger than the non-air cell count.
const MAX_SCHEMATIC_VOLUME: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemFormat {
    SpongeV2,
    SpongeV3,
}

#[derive(Debug, Clone, Copy)]
pub struct ExportStats {
    pub width: i32,
    pub height: i32,
    pub length: i32,
    pub non_air_blocks: usize,
    pub unique_block_states: usize,
}

struct NbtWriter {
    buf: Vec<u8>,
}

impl NbtWriter {
    fn new(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    fn write_string_raw(&mut self, s: &str) {
        let bytes = s.as_bytes();
        self.buf
            .extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        self.buf.extend_from_slice(bytes);
    }

    fn write_header(&mut self, tag_id: u8, name: &str) {
        self.buf.push(tag_id);
        self.write_string_raw(name);
    }

    fn begin_compound(&mut self, name: &str) {
        self.write_header(10, name);
    }
    fn end_compound(&mut self) {
        self.buf.push(0);
    }

    fn write_short(&mut self, name: &str, v: i16) {
        self.write_header(2, name);
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_int(&mut self, name: &str, v: i32) {
        self.write_header(3, name);
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_byte_array(&mut self, name: &str, data: &[u8]) {
        self.write_header(7, name);
        self.buf
            .extend_from_slice(&(data.len() as i32).to_be_bytes());
        self.buf.extend_from_slice(data);
    }

    fn write_int_array(&mut self, name: &str, data: &[i32]) {
        self.write_header(11, name);
        self.buf
            .extend_from_slice(&(data.len() as i32).to_be_bytes());
        for &v in data {
            self.buf.extend_from_slice(&v.to_be_bytes());
        }
    }

    fn write_empty_compound_list(&mut self, name: &str) {
        self.write_header(9, name);
        self.buf.push(10);
        self.buf.extend_from_slice(&0i32.to_be_bytes());
    }
}

#[inline]
fn write_varint(buf: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if v == 0 {
            break;
        }
    }
}

fn encode_y_slice(
    grid: &VoxelGrid,
    id_remap: &[u32],
    min_x: i32,
    max_x: i32,
    min_z: i32,
    max_z: i32,
    y_start: i32,
    y_end: i32,
) -> Vec<u8> {
    let w = (max_x - min_x + 1) as usize;
    let l = (max_z - min_z + 1) as usize;
    let h = (y_end - y_start) as usize;
    let mut out = Vec::with_capacity(w * l * h);

    for y in y_start..y_end {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                let raw_id = grid.get_id(x, y, z) as usize;
                let schem_id = id_remap.get(raw_id).copied().unwrap_or(0);
                write_varint(&mut out, schem_id);
            }
        }
    }
    out
}

pub fn export_schem(
    grid: &VoxelGrid,
    path: &Path,
    data_version: i32,
    format: SchemFormat,
) -> io::Result<ExportStats> {
    let bounds = grid
        .bounds()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Grid is empty"))?;

    let (w, h, l) = (bounds.width(), bounds.height(), bounds.depth());
    if w > i16::MAX as i32 || h > i16::MAX as i32 || l > i16::MAX as i32 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Schematic exceeds max Sponge dimension (32767)",
        ));
    }

    let volume = (w as usize)
        .checked_mul(h as usize)
        .and_then(|v| v.checked_mul(l as usize))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Schematic volume overflow"))?;
    if volume > MAX_SCHEMATIC_VOLUME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "Schematic volume is too large ({volume} blocks); limit is {MAX_SCHEMATIC_VOLUME}"
            ),
        ));
    }

    let palette_len = grid.palette_slice().len().max(1);
    let mut id_remap = vec![u32::MAX; palette_len];
    id_remap[0] = 0;
    let mut used_palette = vec!["minecraft:air".to_string()];

    // Do not let HashMap iteration order determine the exported palette.
    // Mark each state once. Sorting every voxel is expensive for large terrain.
    let mut used_ids = Vec::new();
    for &id in grid.cells.values() {
        let slot = id_remap.get_mut(id as usize).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Unknown block palette index")
        })?;
        if *slot == u32::MAX {
            *slot = 0;
            used_ids.push(id);
        }
    }
    used_ids.sort_unstable_by(|a, b| {
        grid.block_name(*a)
            .cmp(grid.block_name(*b))
            .then_with(|| a.cmp(b))
    });

    for raw_id in used_ids {
        let name = grid.block_name(raw_id);
        if name.len() > u16::MAX as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Block state exceeds NBT string limit",
            ));
        }
        id_remap[raw_id as usize] = used_palette.len() as u32;
        used_palette.push(name.to_string());
    }

    let workers = if volume >= 65_536 && h >= 4 {
        thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(h as usize)
    } else {
        1
    };

    let block_data = if workers <= 1 {
        encode_y_slice(
            grid,
            &id_remap,
            bounds.min_x,
            bounds.max_x,
            bounds.min_z,
            bounds.max_z,
            bounds.min_y,
            bounds.max_y + 1,
        )
    } else {
        let rows_per_worker = (h as usize).div_ceil(workers);
        let chunks: Vec<Vec<u8>> = thread::scope(|s| {
            let mut handles = Vec::with_capacity(workers);
            for i in 0..workers {
                let y0 = bounds.min_y + (i * rows_per_worker) as i32;
                if y0 > bounds.max_y {
                    break;
                }
                let y1 = (y0 + rows_per_worker as i32).min(bounds.max_y + 1);
                let remap_ref = &id_remap;
                handles.push(s.spawn(move || {
                    encode_y_slice(
                        grid,
                        remap_ref,
                        bounds.min_x,
                        bounds.max_x,
                        bounds.min_z,
                        bounds.max_z,
                        y0,
                        y1,
                    )
                }));
            }
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });

        let total_len: usize = chunks.iter().map(Vec::len).sum();
        let mut combined = Vec::with_capacity(total_len);
        for chunk in chunks {
            combined.extend_from_slice(&chunk);
        }
        combined
    };

    if block_data.len() > i32::MAX as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Schematic NBT block data exceeds 2 GiB format limit",
        ));
    }

    let mut nbt = NbtWriter::new(block_data.len() + used_palette.len() * 48 + 512);
    let offset = [bounds.min_x, bounds.min_y, bounds.min_z];

    match format {
        SchemFormat::SpongeV3 => {
            nbt.begin_compound("");
            nbt.begin_compound("Schematic");
            nbt.write_int("Version", 3);
            nbt.write_int("DataVersion", data_version);
            nbt.write_short("Width", w as i16);
            nbt.write_short("Height", h as i16);
            nbt.write_short("Length", l as i16);
            nbt.write_int_array("Offset", &offset);

            nbt.begin_compound("Blocks");
            nbt.begin_compound("Palette");
            for (idx, name) in used_palette.iter().enumerate() {
                nbt.write_int(name, idx as i32);
            }
            nbt.end_compound();
            nbt.write_byte_array("Data", &block_data);
            nbt.write_empty_compound_list("BlockEntities");
            nbt.end_compound();

            nbt.end_compound();
            nbt.end_compound();
        }
        SchemFormat::SpongeV2 => {
            nbt.begin_compound("Schematic");
            nbt.write_int("Version", 2);
            nbt.write_int("DataVersion", data_version);
            nbt.write_short("Width", w as i16);
            nbt.write_short("Height", h as i16);
            nbt.write_short("Length", l as i16);
            nbt.write_int_array("Offset", &offset);
            nbt.write_int("PaletteMax", used_palette.len() as i32);

            nbt.begin_compound("Palette");
            for (idx, name) in used_palette.iter().enumerate() {
                nbt.write_int(name, idx as i32);
            }
            nbt.end_compound();
            nbt.write_byte_array("BlockData", &block_data);
            nbt.end_compound();
        }
    }

    let file = File::create(path)?;
    let mut gz = GzEncoder::new(file, Compression::fast());
    gz.write_all(&nbt.buf)?;
    gz.finish()?;

    Ok(ExportStats {
        width: w,
        height: h,
        length: l,
        non_air_blocks: grid.cells.len(),
        unique_block_states: used_palette.len(),
    })
}
