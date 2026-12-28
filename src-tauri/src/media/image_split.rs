use crate::types::{ImageOptions, SplitDirection};

const MAX_TILES: u32 = 4096;

pub(crate) fn validate_split(options: &ImageOptions) -> Result<(), String> {
    if !(1..=MAX_TILES).contains(&options.split_columns)
        || !(1..=MAX_TILES).contains(&options.split_rows)
        || !(1..=100_000_000).contains(&options.split_width)
        || !(1..=100_000_000).contains(&options.split_height)
    {
        return Err("图片分割参数超出范围".into());
    }
    Ok(())
}

#[derive(Debug)]
pub(super) struct Tile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

struct Axis {
    length: u32,
    count: u32,
    step: Option<u32>,
}

impl Axis {
    fn new(length: u32, enabled: bool, count: u32, step: Option<u32>) -> Self {
        let step = step.filter(|_| enabled);
        let count = if enabled {
            step.map_or(count, |size| length.div_ceil(size))
        } else {
            1
        };
        Self {
            length,
            count,
            step,
        }
    }

    fn boundary(&self, index: u32) -> u32 {
        if let Some(step) = self.step {
            return index.saturating_mul(step).min(self.length);
        }
        // Round cumulative boundaries, so adjacent tiles share the exact same edge.
        (u64::from(index) * u64::from(self.length) / u64::from(self.count)) as u32
    }
}

pub(super) fn plan_tiles(
    options: &ImageOptions,
    width: u32,
    height: u32,
) -> Result<Vec<Tile>, String> {
    validate_split(options)?;
    let columns = Axis::new(
        width,
        options.split_direction != SplitDirection::Rows,
        options.split_columns,
        options.split_by_pixels.then_some(options.split_width),
    );
    let rows = Axis::new(
        height,
        options.split_direction != SplitDirection::Columns,
        options.split_rows,
        options.split_by_pixels.then_some(options.split_height),
    );
    if width == 0 || height == 0 || columns.count > width || rows.count > height {
        return Err(format!(
            "图片为 {width} × {height} 像素，列数不能超过宽度，行数不能超过高度"
        ));
    }
    let count = columns.count.saturating_mul(rows.count);
    if count > MAX_TILES {
        return Err(format!(
            "每张图片最多分割为 {MAX_TILES} 张，请减少行列数或增大切片尺寸"
        ));
    }
    let mut tiles = Vec::with_capacity(count as usize);
    for row in 0..rows.count {
        let y = rows.boundary(row);
        for col in 0..columns.count {
            let x = columns.boundary(col);
            tiles.push(Tile {
                x,
                y,
                width: columns.boundary(col + 1) - x,
                height: rows.boundary(row + 1) - y,
            });
        }
    }
    Ok(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::default_image_options;

    #[test]
    fn single_axis_keeps_the_other_dimension_intact() {
        let mut options = default_image_options();
        options.split_enabled = true;
        options.split_direction = SplitDirection::Columns;
        options.split_columns = 2;
        options.split_rows = 200;
        let tiles = plan_tiles(&options, 11, 4).unwrap();
        assert_eq!(tiles.len(), 2);
        assert_eq!((tiles[0].width, tiles[1].width), (5, 6));
        assert!(tiles.iter().all(|tile| tile.y == 0 && tile.height == 4));

        options.split_direction = SplitDirection::Rows;
        options.split_by_pixels = true;
        options.split_height = 3;
        options.split_width = 1;
        let tiles = plan_tiles(&options, 11, 4).unwrap();
        assert_eq!(tiles.len(), 2);
        assert_eq!((tiles[1].y, tiles[1].height), (3, 1));
        assert!(tiles.iter().all(|tile| tile.x == 0 && tile.width == 11));
        assert_eq!(plan_tiles(&options, 11, 2).unwrap().len(), 1);
    }

    #[test]
    fn invalid_or_excessive_splits_fail_before_allocating_paths() {
        let mut options = default_image_options();
        options.split_enabled = true;
        assert!(plan_tiles(&options, 2, 4).is_err());
        options.split_by_pixels = true;
        options.split_width = 0;
        assert!(plan_tiles(&options, 20, 20).is_err());
        options.split_width = 1;
        options.split_height = 1;
        assert!(plan_tiles(&options, 100_000, 100_000).is_err());
        assert_eq!(plan_tiles(&options, 64, 64).unwrap().len(), 4096);
    }

    #[test]
    fn old_image_presets_default_to_no_split() {
        let defaults = default_image_options();
        let mut legacy = serde_json::to_value(&defaults).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .retain(|key, _| !key.starts_with("split"));
        assert_eq!(
            serde_json::from_value::<ImageOptions>(legacy).unwrap(),
            defaults
        );
    }
}
