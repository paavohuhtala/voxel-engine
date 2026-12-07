/// Tunables for the valley world. Lengths are in metres (= voxels), heights are world y.
#[derive(Clone, Debug)]
pub struct ValleyParams {
    pub map_size_m: f64,
    pub cell_size_m: f64,

    pub floor_y: f64,
    pub valley_radius_m: f64,
    /// Distance over which the floor rises into full mountains.
    pub ring_width_m: f64,
    pub basin_warp_m: f64,
    pub basin_warp_wavelength_m: f64,

    pub mountain_base_m: f64,
    pub mountain_relief_m: f64,
    /// Broad peaks and saddles, with ridges laid over them.
    pub massif_wavelength_m: f64,
    pub ridge_wavelength_m: f64,

    /// Half-angle of the gap in the ring where the valley drains.
    pub outlet_half_angle: f64,
    /// Drop of the valley floor across the valley radius, towards the outlet and the sea.
    pub floor_tilt_m: f64,

    pub sea_level_y: f64,
    /// Distance from the valley centre to the coastline, towards the outlet.
    pub coast_distance_m: f64,
    /// Half-width of the band where land falls to the seabed.
    pub coast_slope_width_m: f64,
    pub shore_depth_m: f64,
    pub open_sea_depth_m: f64,
    /// Distance from the coastline to where the seabed reaches open-sea depth.
    pub shelf_width_m: f64,
    /// Height above sea level that is still beach.
    pub beach_height_m: f64,

    pub hills_height_m: f64,
    pub hills_wavelength_m: f64,
    pub plains_wavelength_m: f64,
    /// Roughly the share of the floor that is plains, in [0, 1].
    pub plains_coverage: f64,

    pub detail_wavelength_m: f64,
    pub floor_detail_m: f64,
    pub mountain_detail_m: f64,

    pub snowline_y: f64,
    pub snowline_jitter_m: f64,
    /// Height band below the snowline covered by snowy grass.
    pub snowy_grass_band_m: f64,
    pub treeline_y: f64,

    /// Slopes are rise over run.
    pub rock_slope: f64,
    pub scree_slope: f64,
    pub snow_max_slope: f64,
    pub tree_max_slope: f64,
}

impl Default for ValleyParams {
    fn default() -> Self {
        let floor_y = 64.0;
        Self {
            map_size_m: 4096.0,
            cell_size_m: 4.0,

            floor_y,
            valley_radius_m: 1000.0,
            ring_width_m: 900.0,
            basin_warp_m: 300.0,
            basin_warp_wavelength_m: 1400.0,

            mountain_base_m: 150.0,
            mountain_relief_m: 700.0,
            massif_wavelength_m: 1800.0,
            ridge_wavelength_m: 1100.0,

            outlet_half_angle: 0.3,
            floor_tilt_m: 20.0,

            sea_level_y: 32.0,
            coast_distance_m: 1550.0,
            coast_slope_width_m: 200.0,
            shore_depth_m: 6.0,
            open_sea_depth_m: 60.0,
            shelf_width_m: 1500.0,
            beach_height_m: 1.5,

            hills_height_m: 40.0,
            hills_wavelength_m: 450.0,
            plains_wavelength_m: 1200.0,
            plains_coverage: 0.5,

            detail_wavelength_m: 32.0,
            floor_detail_m: 0.75,
            mountain_detail_m: 4.0,

            snowline_y: floor_y + 450.0,
            snowline_jitter_m: 30.0,
            snowy_grass_band_m: 20.0,
            treeline_y: floor_y + 280.0,

            rock_slope: 1.0,
            scree_slope: 0.6,
            snow_max_slope: 1.5,
            tree_max_slope: 0.7,
        }
    }
}
