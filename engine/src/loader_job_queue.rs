use std::time::Instant;

use crossbeam::queue::SegQueue;
use crossbeam_channel::{Receiver, Sender};
use glam::Vec3;

use crate::{
    camera::Camera,
    chunk_loader::ChunkLoaderJob,
    limits::UNLOAD_DISTANCE,
    voxels::{chunk::CHUNK_SIZE, coord::ChunkPos},
};

const JOB_TYPE_COUNT: usize = 2;

/// Added to the camera's field of view (half-angle of the screen diagonal) to cover turning while a job waits in the queue.
const VIEW_CONE_MARGIN_RADIANS: f32 = 15.0 * std::f32::consts::PI / 180.0;
/// How much further away a chunk directly behind the camera counts as, compared to one in view.
const BEHIND_FACTOR: f32 = 2.0;
/// A popped job is moved to a later bucket if its rank has grown by more than this since it was queued.
const REQUEUE_SLACK: u32 = 2;
/// Covers the furthest chunk (a cube corner beyond the unload distance) directly behind the camera.
pub const RANK_BUCKETS: u32 = (UNLOAD_DISTANCE as u32 * 2 + 1) * BEHIND_FACTOR as u32;

#[derive(Copy, Clone, Debug)]
pub enum JobType {
    Generation,
    Meshing,
}

impl JobType {
    fn index(self) -> usize {
        match self {
            JobType::Meshing => 0,
            JobType::Generation => 1,
        }
    }
}

#[derive(Copy, Clone, Debug)]
pub struct JobPriority {
    /// Lower is more urgent. See `Viewpoint::rank`.
    pub rank: u32,
    pub job_type: JobType,
}

/// Where the camera is and where it looks, for prioritizing chunk jobs.
#[derive(Copy, Clone, Debug, Default)]
pub struct Viewpoint {
    eye: Vec3,
    forward: Vec3,
    /// Cosine of the view cone's half-angle: the field of view plus a margin.
    view_cone_cos: f32,
}

impl Viewpoint {
    pub fn from_camera(camera: &Camera) -> Self {
        // A perspective projection scales x and y by 1 / tan(half the field of view) on each axis.
        let tan_half_x = 1.0 / camera.projection_matrix.x_axis.x;
        let tan_half_y = 1.0 / camera.projection_matrix.y_axis.y;
        let half_diagonal = (tan_half_x * tan_half_x + tan_half_y * tan_half_y)
            .sqrt()
            .atan();
        let half_angle = (half_diagonal + VIEW_CONE_MARGIN_RADIANS).min(std::f32::consts::PI);

        Viewpoint {
            eye: camera.eye,
            forward: (camera.target - camera.eye).normalize_or_zero(),
            view_cone_cos: half_angle.cos(),
        }
    }

    /// The chunk's distance from the camera in chunks, scaled up for chunks outside the view direction.
    pub fn rank(&self, pos: ChunkPos) -> u32 {
        let to_chunk = pos.center() - self.eye;
        let distance = to_chunk.length() / CHUNK_SIZE as f32;
        let cos = to_chunk.normalize_or_zero().dot(self.forward);
        // 1 inside the view cone, rising linearly to BEHIND_FACTOR directly behind the camera.
        let outside_view =
            (self.view_cone_cos - cos).max(0.0) / (self.view_cone_cos + 1.0).max(f32::EPSILON);
        let factor = 1.0 + outside_view * (BEHIND_FACTOR - 1.0);
        (distance * factor) as u32
    }

    pub fn priority(&self, pos: ChunkPos, job_type: JobType) -> JobPriority {
        JobPriority {
            rank: self.rank(pos),
            job_type,
        }
    }
}

/// A job and the time it was pushed, for measuring queue wait times.
pub struct QueuedJob {
    pub job: ChunkLoaderJob,
    pub queued_at: Instant,
}

/// Jobs bucketed by rank. Within a bucket, meshing jobs go first, then jobs in the order they were pushed.
pub struct LoaderJobQueue {
    queues: Box<[[SegQueue<QueuedJob>; JOB_TYPE_COUNT]]>,
    job_available_sender: Sender<()>,
    job_available_receiver: Receiver<()>,
}

impl Default for LoaderJobQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl LoaderJobQueue {
    pub fn new() -> Self {
        // Capacity 1: coalesce multiple pushes into a single wakeup.
        let (job_available_sender, job_available_receiver) = crossbeam_channel::bounded(1);

        let queues = (0..RANK_BUCKETS)
            .map(|_| [SegQueue::new(), SegQueue::new()])
            .collect();

        LoaderJobQueue {
            queues,
            job_available_sender,
            job_available_receiver,
        }
    }

    pub fn subscribe(&self) -> Receiver<()> {
        self.job_available_receiver.clone()
    }

    fn bucket_index(&self, rank: u32) -> usize {
        (rank as usize).min(self.queues.len() - 1)
    }

    fn bucket(&self, rank: u32, job_type: JobType) -> &SegQueue<QueuedJob> {
        &self.queues[self.bucket_index(rank)][job_type.index()]
    }

    pub fn push(&self, job: ChunkLoaderJob, priority: JobPriority) {
        self.bucket(priority.rank, priority.job_type)
            .push(QueuedJob {
                job,
                queued_at: Instant::now(),
            });
        let _ = self.job_available_sender.try_send(());
    }

    pub fn push_batch(&self, jobs: impl IntoIterator<Item = (ChunkLoaderJob, JobPriority)>) {
        let mut pushed_any = false;
        let queued_at = Instant::now();

        for (job, priority) in jobs {
            self.bucket(priority.rank, priority.job_type)
                .push(QueuedJob { job, queued_at });
            pushed_any = true;
        }

        if pushed_any {
            let _ = self.job_available_sender.try_send(());
        }
    }

    /// Pops the most urgent job. Ranks are recomputed from `viewpoint`, and jobs that have become
    /// less urgent since they were queued (for example because the camera turned away) are moved back.
    pub fn pop(&self, viewpoint: &Viewpoint) -> Option<QueuedJob> {
        for (index, queues_for_rank) in self.queues.iter().enumerate() {
            // Prefer meshing over generation at the same rank.
            for job_type in [JobType::Meshing, JobType::Generation] {
                let queue = &queues_for_rank[job_type.index()];
                while let Some(job) = queue.pop() {
                    let target = self.bucket_index(viewpoint.rank(job.job.key().pos));
                    // Moved jobs only go to later buckets, so this loop ends.
                    if target > index + REQUEUE_SLACK as usize {
                        self.queues[target][job_type.index()].push(job);
                        continue;
                    }
                    return Some(job);
                }
            }
        }

        None
    }

    /// Drains all queues and returns the number of removed jobs.
    pub fn clear(&self) -> usize {
        let mut removed = 0usize;

        for queues_for_rank in self.queues.iter() {
            for queue in queues_for_rank.iter() {
                while let Some(_job) = queue.pop() {
                    removed += 1;
                }
            }
        }

        removed
    }
}
