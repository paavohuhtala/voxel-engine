// Horizontal view distance from the current chunk, per side
pub const VIEW_DISTANCE: i32 = 64;
pub const LOAD_DISTANCE: i32 = VIEW_DISTANCE + 4;
pub const UNLOAD_DISTANCE: i32 = LOAD_DISTANCE + 2;

// The terrain is a heightfield, so chunks far above or below the camera are rarely visible
pub const VERTICAL_VIEW_DISTANCE: i32 = 8;
pub const VERTICAL_LOAD_DISTANCE: i32 = VERTICAL_VIEW_DISTANCE + 1;
pub const VERTICAL_UNLOAD_DISTANCE: i32 = VERTICAL_LOAD_DISTANCE + 2;
