# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

A Rust voxel engine (edition 2024) rendering with wgpu 30. Cargo workspace with three crates:

- `engine` — renderer-agnostic core: voxel storage, chunk streaming, world generation, meshing, physics (rapier3d/parry3d), config, fixed-timestep game loop.
- `renderer` — wgpu renderer: GPU memory allocators, render passes, WESL shaders.
- `game` — the binary: winit window, egui debug UI, wires `engine` + `renderer` together.

Dependency direction is `game → renderer → engine`. `engine` must not depend on wgpu-specific renderer types; it talks to the renderer through traits (see below).

## Commands

Run everything from the workspace root: assets (`assets/defs/blocks.ron`, `assets/fonts`, `assets/textures`) and config files are loaded via paths relative to the CWD. `game` is the only default workspace member, so `cargo run` starts it, and other commands need `--workspace` to cover every crate.

```sh
cargo run                            # run the game (RUST_LOG=info for logs)
cargo check --workspace              # fast type check
cargo clippy --workspace --all-targets   # lint
cargo fmt
cargo test --workspace               # all tests (`engine` and `worldgen` have tests)
cargo test -p engine greedy_mesher   # tests matching a filter
cargo build --profile profiling --features superluminal   # profiling build (profiler-build.ps1)
```

`bacon` is configured (`bacon.toml`): `bacon` (check), `bacon clippy-all`, `bacon test`, `bacon run`.

Dev profile uses `opt-level = 1` for workspace crates and `3` for dependencies, so debug builds are playable.

Runtime config is stored in `engine.ron`, `client.ron`, `renderer.ron` at the root (gitignored, auto-created with defaults by `ConfigManager`, written back debounced on change).

In-game keys: Esc quit, F2 toggle AO, F3 toggle camera movement, F4 face debug colors, F5 chunk bounds.

## Architecture

### Chunks and voxel storage

Chunks are 16³ (`CHUNK_SIZE`). `ChunkData` is either a single solid voxel or a palette-packed `PackedChunk` (bits per voxel grows with the palette). `UnpackedChunk` is a flat array used temporarily for meshing. Coordinate newtypes in `voxels/coord.rs` (`WorldPos`, `ChunkPos`, `LocalPos`, `WorldPosF`) — use their conversions rather than raw `IVec3` math.

The world is `World<T>` holding `Arc<DashMap<ChunkPos, Chunk>>`, shared between the main thread and loader threads. `T: IChunkRenderState` is the per-chunk GPU state; `engine` uses `()` and the renderer uses `ChunkRenderState` (`renderer::renderer_types::RenderWorld = World<ChunkRenderState>`). Render states are not stored in `Chunk`: `WorldRenderer` owns them in its own map, keyed by position.

### Chunk lifecycle (`engine/src/chunk_loader.rs`, `voxels/chunk.rs`)

Each chunk has an atomic `ChunkState` machine: `Initial → InGenerationQueue → Generating → Loaded → InMeshingQueue → Meshing → WaitingForRendererFlush → Ready | ReadyEmpty`, with `Unloaded` as a terminal state. Transitions use `try_transition` (CAS); `ChunkHandle`s can outlive map entries and observe `Unloaded`. Per-state counts are tracked in `world_stats::CHUNKS_BY_STATE`.

A chunk is only meshed once all 6 neighbors are generated, tracked by an atomic neighbor bitmask (`ChunkNeighborState`, bit index = `Face` order).

Threads:
- **Coordinator** (`ChunkLoader::run`) — receives worker events and enqueues meshing jobs.
- **Camera worker** — when the camera enters a new chunk, enqueues generation for chunks that entered the load box and unloads those that left the (larger) unload box, using `ChunkBox::for_each_not_in`; a jump with no overlap is a `WorldReset`.
- **Worker pool** (logical cores minus 4) — pulls jobs from the shared `LoaderJobQueue`, prioritized by Chebyshev distance to the camera and job type; generates voxels via `WorldGenerator`, meshes via `GreedyMesher`, and uploads meshes through the render context.

Distances live in `engine/src/limits.rs`: horizontal `VIEW_DISTANCE`, `LOAD_DISTANCE`, `UNLOAD_DISTANCE` and much smaller `VERTICAL_*` counterparts, so loaded regions are boxes around the camera chunk; renderer GPU capacity (`renderer/src/rendering/limits.rs`) is derived from them.

### Engine ↔ renderer boundary

`IChunkRenderContext` / `IChunkRenderState` (in `voxels/chunk.rs`) let loader workers upload meshes without knowing about wgpu. The renderer's `ChunkRenderContext` batches writes in a `BufferUpdateBatcher`; `flush()` produces a command buffer sent back in `ChunkLoaderEvent::ChunkMeshesReady`. On the main thread, `WorldRenderer::sync_with_world` drains loader events, submits the command buffers, moves chunks to `Ready`/`ReadyEmpty` and stores their render states. Only the main thread drops render states, after submitting the copies that write to them.

### Meshing and GPU data

The greedy mesher outputs `PackedVoxelFace`s (6 bytes: position, face direction, size, per-vertex AO, texture index), split into opaque and transparent faces. Rendering uses instanced quads expanded in the vertex shader — no per-chunk vertex/index buffers. If you change the face bit layout, update `engine/src/mesh_generation/chunk_mesh.rs`, `renderer/assets/shaders/common/packed_face.wesl`, and `renderdoc/formats.md` together.

GPU memory: one big face buffer managed by `GpuHeap<T>` (variable-size, `offset-allocator`) and a per-chunk metadata buffer via `GpuPool<T>` (fixed-size slots). Handles free their allocation on drop.

### Render passes (`renderer/src/rendering/passes/`)

GPU-driven world rendering in `world_geo.rs`: a compute reset pass, a compute pass that frustum-culls chunks and writes indirect draw commands, then a single multi-draw-indirect (with count, when supported) draw. Then sky, optional chunk-bounds debug, and a postfx chain. The sky and world passes write an `Rgba16Float` HDR scene target plus `Rg16Float` motion vectors (`SCENE_COLOR_TARGETS`); the projection is jittered for TAA (`passes/taa.rs`, ported from Bevy), which resolves in HDR. Postfx then tonemaps (Khronos PBR Neutral) and dithers into the sRGB surface. World rendering is camera-relative: the camera uniform has `camera_chunk` + `camera_offset_in_chunk` and translation-free matrices, and shaders get positions with `camera_relative_chunk_origin` rather than world-space f32 positions.

### Shaders

Shaders are WESL in `renderer/assets/shaders/`. Every top-level shader is a `ShaderId` variant in `renderer/src/rendering/shaders/shader_id.rs`, a file that `renderer/build.rs` also `include!`s. `build.rs` compiles them to WGSL in `OUT_DIR`, which is embedded in the binary and used at startup. Passes get their shader modules from `ShaderLibrary` and build pipelines in a `create_pipeline(s)` method, so they can be rebuilt.

Shader hot reloading (the `shader-hot-reload` feature, on by default, and `enable_shader_hot_reload` in `renderer.ron`): `ShaderWatcher` watches the shader directory, recompiles every shader with `wesl` on a background thread and validates the result with naga. `WorldRenderer::reload_shaders` then rebuilds every pipeline inside a wgpu error scope, and keeps the old pipelines if anything fails. A new pipeline must be added to `reload_shaders`, or it won't be reloaded.

### Game loop and frame flow

`engine::game_loop::GameLoop` runs a fixed 60 Hz `update` and variable-rate `render` with a blending factor; the renderer interpolates the camera using it (`renderer/src/interpolated.rs`). `game/src/application.rs` (winit `ApplicationHandler`) creates the renderer on `resumed`, then builds the world with the renderer's `ChunkRenderContext`; `game/src/main.rs` chooses the world generator (noise by default, test generators in `worldgen/test_world_generators.rs`).

### Blocks and textures

Block types are defined in `assets/defs/blocks.ron` (id, name, per-face textures). `BlockDatabase` loads them and the textures; workers use the lightweight `BlockDatabaseSlim` (block id → texture indices). Textures are `.png` with `.aseprite` sources in `assets/textures/`.
