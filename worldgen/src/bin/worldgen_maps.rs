//! Writes the valley map's layers as PNGs:
//! `cargo run -p worldgen --release --bin worldgen-maps -- --seed 1 --out target/worldgen --extent 8192`.
//! `--extent` sets the width in metres of the relief preview, which can reach past the map edge.

use std::path::PathBuf;

use anyhow::Context;
use glam::{DVec2, DVec3};
use image::{GrayImage, ImageBuffer, Luma, RgbImage};
use worldgen::{SurfaceRules, ValleyMap, ValleyParams};

struct Args {
    seed: u32,
    out: PathBuf,
    extent_m: Option<f64>,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut args = Args {
        seed: 123_456,
        out: PathBuf::from("target/worldgen"),
        extent_m: None,
    };
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        let mut value = || iter.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--seed" => args.seed = value()?.parse()?,
            "--out" => args.out = value()?.into(),
            "--extent" => args.extent_m = Some(value()?.parse()?),
            _ => {
                anyhow::bail!("unknown argument {arg}; expected --seed N --out DIR --extent METRES")
            }
        }
    }
    Ok(args)
}

fn main() -> anyhow::Result<()> {
    pretty_env_logger::formatted_builder()
        .filter_level(log::LevelFilter::Info)
        .init();
    let args = parse_args()?;
    std::fs::create_dir_all(&args.out)?;

    let params = ValleyParams::default();
    let map = ValleyMap::generate(args.seed, params.clone());
    let rules = SurfaceRules::new(args.seed, params.clone());
    let side = map.side() as u32;

    let heights = map.height.cells();
    let min_height = heights.iter().fold(f32::MAX, |a, &b| a.min(b));
    let max_height = heights.iter().fold(f32::MIN, |a, &b| a.max(b));

    let height_image: ImageBuffer<Luma<u16>, Vec<u16>> =
        ImageBuffer::from_fn(side, side, |x, z| {
            let h = map.height.get(x as usize, z as usize);
            Luma([((h - min_height) / (max_height - min_height) * u16::MAX as f32) as u16])
        });
    height_image.save(args.out.join("height.png"))?;

    let mask_image = GrayImage::from_fn(side, side, |x, z| {
        Luma([(map.mountain_mask.get(x as usize, z as usize) * 255.0) as u8])
    });
    mask_image.save(args.out.join("mountain_mask.png"))?;

    let slope_image = GrayImage::from_fn(side, side, |x, z| {
        Luma([(map.slope_at_cell(x as usize, z as usize).min(1.0) * 255.0) as u8])
    });
    slope_image.save(args.out.join("slope.png"))?;

    let light = DVec3::new(-1.0, 1.5, -1.0).normalize();
    let extent = args.extent_m.unwrap_or(params.map_size_m);
    let pixel_m = extent / side as f64;
    let world_at = |x: u32, z: u32| (DVec2::new(x as f64, z as f64) + 0.5) * pixel_m - extent / 2.0;
    let relief_image = RgbImage::from_fn(side, side, |x, z| {
        let world = world_at(x, z);
        let h = |offset: DVec2| map.height_at(world + offset * pixel_m);
        let height = h(DVec2::ZERO);
        let dx = (h(DVec2::X) - h(-DVec2::X)) / (2.0 * pixel_m);
        let dz = (h(DVec2::Y) - h(-DVec2::Y)) / (2.0 * pixel_m);
        let normal = DVec3::new(-dx, 1.0, -dz).normalize();
        let shade = 0.35 + 0.65 * normal.dot(light).max(0.0);

        if height < params.sea_level_y {
            let depth = ((params.sea_level_y - height) / 60.0).min(1.0);
            let shallow = DVec3::new(70.0, 130.0, 180.0);
            let deep = DVec3::new(20.0, 50.0, 100.0);
            let color = shallow.lerp(deep, depth);
            return image::Rgb([color.x as u8, color.y as u8, color.z as u8]);
        }
        let slope = (dx * dx + dz * dz).sqrt();
        let surface = rules.classify(world, height, slope, map.mountain_mask_at(world));
        image::Rgb(surface.preview_color().map(|c| (c as f64 * shade) as u8))
    });
    relief_image.save(args.out.join("relief.png"))?;

    let stats = map.floor_stats();
    println!(
        "seed {}: heights {min_height:.0}..{max_height:.0}, valley floor {:.2} km², {:.0}% buildable (slope < 1:20)",
        args.seed,
        stats.floor_area_km2,
        stats.buildable_share * 100.0
    );
    println!("wrote layers to {}", args.out.display());
    Ok(())
}
