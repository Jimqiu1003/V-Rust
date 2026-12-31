//! Keep local recording on the capture clock during a short encoder stall.
//! On the fast path a picture moves by reference, with no staging file.
//! Short backlogs use bounded RAM. Only the scheduler spills to disk.
//! No filesystem work on the render or audio callback threads.
//! A slow live endpoint must never build this delay.
use super::{Capture, Failure, media::Fps, mux};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    sync::{Arc, Mutex},
    time::Duration,
};

const DIRECT: usize = 3;
const MAX_BYTES: u64 = 768 << 20;
const FREE_MARGIN: u64 = 2 << 30;
const MAX_SECONDS: f64 = 4.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Interruption {
    QueueFull,
    Storage,
}

pub(super) type Notice = Arc<std::sync::OnceLock<Interruption>>;

#[derive(Default, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Report {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<Interruption>,
    pub queued_peak: usize,
    pub saved_frames: u64,
    #[serde(default)]
    pub memory_frames: u64,
    #[serde(default)]
    pub memory_peak_bytes: usize,
    #[serde(default)]
    pub rescued_frames: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_issue: Option<String>,
    pub save_max_us: u64,
    pub replaced_updates: u64,
    pub file_peak_bytes: u64,
    pub launch_ms: u64,
    pub write_max_ms: u64,
}

// A slot returns to the free list only when the writer and any holders of a
// repeated picture have released it. Pending pictures never share writable bytes.
struct Slot {
    file: Arc<Mutex<File>>,
    free: Sender<usize>,
    index: usize,
    length: usize,
    crc: u32,
}
impl Drop for Slot {
    fn drop(&mut self) {
        let _ = self.free.try_send(self.index);
    }
}

fn access(file: &Mutex<File>, offset: u64) -> io::Result<std::sync::MutexGuard<'_, File>> {
    let mut file = file.lock().map_err(|_| io::ErrorKind::Other)?;
    file.seek(SeekFrom::Start(offset))?;
    Ok(file)
}
impl Slot {
    fn read(&self, scratch: &mut Vec<u8>) -> io::Result<()> {
        scratch.resize(self.length, 0);
        let at = self.index as u64 * self.length as u64;
        access(&self.file, at)?.read_exact(scratch)?;
        if crc32fast::hash(scratch) != self.crc {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

fn slots(free: u64, size: usize, cap: usize) -> usize {
    (free.saturating_sub(FREE_MARGIN).min(MAX_BYTES) / size.max(1) as u64).min(cap as u64) as usize
}

struct Store {
    file: Arc<Mutex<File>>,
    free: Sender<usize>,
    slots: Receiver<usize>,
    size: usize,
    allocated: usize,
}
impl Store {
    fn new(size: usize, cap: usize) -> io::Result<Self> {
        let free = stage_window::free_bytes(&std::env::temp_dir()).unwrap_or(0);
        let count = slots(free, size, cap);
        if count == 0 || size == 0 {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let (free, slots) = bounded(count);
        Ok(Self {
            file: Arc::new(Mutex::new(tempfile::tempfile()?)),
            free,
            slots,
            size,
            allocated: 0,
        })
    }
    fn save(&mut self, bytes: &[u8]) -> io::Result<Arc<Slot>> {
        if bytes.len() != self.size {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let index = match self.slots.try_recv() {
            Ok(recycled) => recycled,
            Err(_) if self.allocated < self.slots.capacity().unwrap() => {
                let next = self.allocated;
                self.allocated += 1;
                next
            }
            Err(_) => return Err(io::ErrorKind::StorageFull.into()),
        };
        let slot = Arc::new(Slot {
            file: self.file.clone(),
            free: self.free.clone(),
            index,
            length: self.size,
            crc: crc32fast::hash(bytes),
        });
        let at = index as u64 * self.size as u64;
        access(&self.file, at)?.write_all(bytes)?;
        Ok(slot)
    }
}

const MEMORY_FIRST: usize = 24 << 20;
const MEMORY_LIMIT: usize = 32 << 20;

// No pixel buffers are allocated for an empty queue or a live endpoint.
// Weak references count the actual pictures, including the one being
// written and any held repeats, without keeping the pixel arrays alive.
struct Staging {
    file: Option<Store>,
    held: Vec<(std::sync::Weak<Vec<u8>>, usize)>,
    soft: usize,
    hard: usize,
}
impl Default for Staging {
    fn default() -> Self {
        Self {
            file: None,
            held: Vec::new(),
            soft: MEMORY_FIRST,
            hard: MEMORY_LIMIT,
        }
    }
}

impl Staging {
    fn buffer(&mut self, bytes: &[u8], limit: usize, report: &mut Report) -> Option<Picture> {
        if bytes.is_empty() || bytes.len() > limit {
            return None;
        }
        self.held.retain(|(frame, _)| frame.strong_count() > 0);
        let used = self.held.iter().map(|(_, len)| *len).sum::<usize>();
        if used > limit - bytes.len() {
            return None;
        }
        let mut copy = Vec::new();
        copy.try_reserve_exact(bytes.len()).ok()?;
        copy.extend_from_slice(bytes);
        let data = Arc::new(copy);
        self.held.push((Arc::downgrade(&data), bytes.len()));
        report.memory_peak_bytes = report.memory_peak_bytes.max(used + bytes.len());
        report.memory_frames += 1;
        Some(Picture::Buffered(data))
    }

    fn save(&mut self, bytes: &[u8], capacity: usize, report: &mut Report) -> io::Result<Picture> {
        if let Some(frame) = self.buffer(bytes, self.soft, report) {
            return Ok(frame);
        }
        let mut operation = "open";
        let result = (|| {
            if self.file.is_none() {
                self.file = Some(Store::new(bytes.len(), capacity)?);
            }
            operation = "write";
            self.file.as_mut().unwrap().save(bytes)
        })();
        match result {
            Ok(slot) => {
                report.saved_frames += 1;
                let end = (slot.index + 1) as u64 * slot.length as u64;
                report.file_peak_bytes = report.file_peak_bytes.max(end);
                Ok(Picture::Stored(slot))
            }
            Err(error) => {
                report.note(operation, &error);
                // Storage becoming inaccessible must not defeat the cap.
                // Never hide an inconsistent frame or replace a failed read.
                if !matches!(
                    error.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData
                ) && let Some(frame) = self.buffer(bytes, self.hard, report)
                {
                    report.rescued_frames += 1;
                    return Ok(frame);
                }
                Err(error)
            }
        }
    }
}

impl Report {
    fn note(&mut self, operation: &str, error: &io::Error) {
        self.first_issue.get_or_insert_with(|| {
            // Error categories and OS codes only. No recording or user paths.
            let kind = error.kind();
            match error.raw_os_error() {
                Some(code) => format!("{operation} {kind:?} ({code})"),
                None => format!("{operation} {kind:?}"),
            }
        });
    }
}

#[derive(Clone)]
enum Picture {
    Direct(Capture),
    Stored(Arc<Slot>),
    Buffered(Arc<Vec<u8>>),
}

pub(super) struct Frame {
    image: Picture,
    pub cutoff: Option<u64>,
}

impl Frame {
    pub fn write(
        &self,
        pipe: &mut mux::Mux<impl Write>,
        scratch: &mut Vec<u8>,
        pcm: &[f32],
    ) -> io::Result<()> {
        match &self.image {
            Picture::Direct(image) => image.with_bytes(scratch, |bytes| pipe.push(bytes, pcm)),
            Picture::Buffered(bytes) => pipe.push(bytes, pcm),
            Picture::Stored(slot) => {
                slot.read(scratch)?;
                pipe.push(scratch, pcm)
            }
        }
    }

    #[cfg(test)]
    pub fn bytes(&self) -> Vec<u8> {
        let mut data = Vec::new();
        match &self.image {
            Picture::Direct(pic) => pic.with_bytes(&mut data, |raw| Ok(raw.to_vec())).unwrap(),
            Picture::Buffered(bytes) => bytes.as_ref().clone(),
            Picture::Stored(slot) => {
                slot.read(&mut data).unwrap();
                data
            }
        }
    }
}

pub(super) struct Queue {
    tx: Sender<Frame>,
    local: bool,
    staging: Staging,
    scratch: Vec<u8>,
    repeat: Option<Picture>,
    pub report: Report,
}
impl Queue {
    pub fn new(local: bool, fps: Fps) -> (Self, Receiver<Frame>) {
        let capacity = if local {
            ((fps.as_f64() * MAX_SECONDS).ceil() as usize).clamp(DIRECT, 240)
        } else {
            2
        };
        let (tx, rx) = bounded(capacity);
        let queue = Self {
            tx,
            local,
            staging: Staging::default(),
            scratch: Vec::new(),
            repeat: None,
            report: Report::default(),
        };
        (queue, rx)
    }

    fn stage(&mut self, image: &Capture, fresh: bool) -> Result<Picture, Failure> {
        if fresh {
            self.repeat = None;
        }
        // Only one writer receives from this queue. A concurrent dequeue can
        // make a spill unnecessary but can never overrun the storage bound.
        if !self.local || self.tx.len() < DIRECT {
            self.repeat = None;
            if self
                .staging
                .file
                .as_ref()
                .is_some_and(|s| Arc::strong_count(&s.file) == 1)
            {
                self.staging.file = None;
                self.scratch = Vec::new();
            }
            return Ok(Picture::Direct(image.clone()));
        }
        if !fresh {
            return Ok(match &self.repeat {
                Some(saved) => saved.clone(),
                None => Picture::Direct(image.clone()),
            });
        }
        let start = std::time::Instant::now();
        let cap = self.tx.capacity().unwrap();
        let mut received = false;
        let result = image.with_bytes(&mut self.scratch, |bytes| {
            received = true;
            self.staging.save(bytes, cap, &mut self.report)
        });
        self.report.save_max_us = self
            .report
            .save_max_us
            .max(start.elapsed().as_micros() as u64);
        let picture = result.map_err(|err| {
            if !received {
                self.report.note("readback", &err);
            }
            Failure::Buffer
        })?;
        self.repeat = Some(picture.clone());
        Ok(picture)
    }

    pub fn push(
        &mut self,
        image: &Capture,
        fresh: bool,
        cutoff: Option<u64>,
        timeout: Duration,
    ) -> Result<(), Failure> {
        if self.local && self.tx.is_full() {
            self.report.interruption = Some(Interruption::QueueFull);
            return Err(Failure::Buffer);
        }
        let frame = Frame {
            image: self.stage(image, fresh).inspect_err(|_| {
                self.report.interruption = Some(Interruption::Storage);
            })?,
            cutoff,
        };
        self.report.queued_peak = self
            .report
            .queued_peak
            .max((self.tx.len() + 1).min(self.tx.capacity().unwrap()));
        self.tx.send_timeout(frame, timeout).map_err(|e| {
            if e.is_timeout() {
                Failure::Blocked
            } else {
                Failure::Interrupted
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, ColorImage};

    #[test]
    fn short_stall_does_not_open_a_file_or_duplicate_the_held_picture() {
        let (mut queue, rx) = Queue::new(true, Fps::default());
        for i in 0..11 {
            queue.push(&picture(i), true, None, Duration::ZERO).unwrap();
        }
        queue
            .push(&picture(10), false, Some(2400), Duration::ZERO)
            .unwrap();
        assert_eq!(queue.report.memory_frames, 8);
        assert_eq!(queue.report.memory_peak_bytes, 8 * 128);
        assert_eq!(queue.report.saved_frames, 0);
        assert!(queue.staging.file.is_none());
        for i in 0..11 {
            assert_eq!(rx.try_recv().unwrap().bytes(), [i, 33, 65, 255].repeat(32));
        }
        let last = rx.try_recv().unwrap();
        assert_eq!(last.bytes(), [10, 33, 65, 255].repeat(32));
        assert_eq!(last.cutoff, Some(2400));
    }

    #[test]
    fn retained_bytes_include_writer_and_repeats_then_return_to_the_budget() {
        let mut staging = Staging {
            soft: 8,
            hard: 16,
            ..Default::default()
        };
        let mut report = Report::default();
        let first = staging.save(&[1; 8], 4, &mut report).unwrap();
        let repeat = first.clone();
        drop(first);
        let second = staging.save(&[2; 8], 4, &mut report).unwrap();
        assert!(matches!(second, Picture::Stored(_)));
        drop(repeat);
        let third = staging.save(&[3; 8], 4, &mut report).unwrap();
        assert!(matches!(third, Picture::Buffered(_)));
        assert_eq!(report.memory_peak_bytes, 8);
        assert_eq!(report.saved_frames, 1);
        assert_eq!(report.rescued_frames, 0);
        assert!(report.first_issue.is_none());
    }

    #[test]
    fn read_only_spill_has_bounded_recovery_and_keeps_the_accepted_prefix() {
        let (mut queue, rx) = Queue::new(true, Fps::default());
        for i in 0..3 {
            queue.push(&picture(i), true, None, Duration::ZERO).unwrap();
        }
        // Only introduce the failing file when the writer is actually behind.
        // The idle fast path correctly discards an unused staging file.
        let path = tempfile::NamedTempFile::new().unwrap();
        let mut store = Store::new(128, 120).unwrap();
        store.file = Arc::new(Mutex::new(File::open(path.path()).unwrap()));
        queue.staging = Staging {
            file: Some(store),
            soft: 128,
            hard: 256,
            held: Vec::new(),
        };
        for i in 3..5 {
            queue.push(&picture(i), true, None, Duration::ZERO).unwrap();
        }
        assert_eq!(queue.report.memory_frames, 2);
        assert_eq!(queue.report.memory_peak_bytes, 256);
        assert_eq!(queue.report.rescued_frames, 1);
        assert_eq!(queue.report.saved_frames, 0);
        assert!(
            queue
                .report
                .first_issue
                .as_deref()
                .unwrap()
                .starts_with("write ")
        );
        assert!(queue.report.interruption.is_none());
        assert_eq!(
            queue.push(&picture(5), true, None, Duration::ZERO),
            Err(Failure::Buffer)
        );
        assert_eq!(queue.report.interruption, Some(Interruption::Storage));
        assert_eq!(queue.report.memory_peak_bytes, 256);
        assert_eq!(rx.len(), 5);
        drop(queue);
        for i in 0..5 {
            assert_eq!(rx.try_recv().unwrap().bytes(), [i, 33, 65, 255].repeat(32));
        }
    }

    #[test]
    fn full_hd_nv12_has_eight_memory_slots_then_spills() {
        let mut staging = Staging::default();
        let mut report = Report::default();
        let payload = vec![37; 1920 * 1080 * 3 / 2];
        let live: Vec<_> = (0..9)
            .map(|_| staging.save(&payload, 120, &mut report).unwrap())
            .collect();
        assert!(matches!(live[8], Picture::Stored(_)));
        assert_eq!(report.memory_frames, 8);
        assert_eq!(report.memory_peak_bytes, 8 * payload.len());
        assert!(report.memory_peak_bytes <= MEMORY_FIRST);
        assert_eq!(report.file_peak_bytes, payload.len() as u64);
        let spare1 = staging.buffer(&payload, MEMORY_LIMIT, &mut report).unwrap();
        let spare2 = staging.buffer(&payload, MEMORY_LIMIT, &mut report).unwrap();
        assert!(
            staging
                .buffer(&payload, MEMORY_LIMIT, &mut report)
                .is_none()
        );
        assert_eq!(report.memory_peak_bytes, 10 * payload.len());
        drop((spare1, spare2));
        assert!(report.memory_peak_bytes <= MEMORY_LIMIT);
    }

    fn picture(i: u8) -> Capture {
        Capture::Pixels(Arc::new(ColorImage::new(
            [8, 4],
            Color32::from_rgb(i, 33, 65),
        )))
    }

    #[test]
    fn stalled_local_writer_roundtrips_105_independent_frames_in_order() {
        let (mut queue, rx) = Queue::new(true, Fps::default());
        queue.staging.soft = 0;
        for i in 0..105 {
            queue.push(&picture(i), true, None, Duration::ZERO).unwrap();
        }
        assert_eq!(queue.report.saved_frames, 102);
        assert_eq!(queue.report.file_peak_bytes, 102 * 128);
        let file = Arc::downgrade(&queue.staging.file.as_ref().unwrap().file);
        for i in 0..105 {
            assert_eq!(rx.try_recv().unwrap().bytes(), [i, 33, 65, 255].repeat(32));
        }
        queue
            .push(&picture(105), true, None, Duration::ZERO)
            .unwrap();
        assert!(file.upgrade().is_none());
        assert!(queue.staging.file.is_none());
        assert_eq!(
            rx.try_recv().unwrap().bytes(),
            [105, 33, 65, 255].repeat(32)
        );
    }
    #[test]
    fn storage_is_not_reused_while_a_repeat_is_held_and_corruption_never_reaches_mux() {
        let mut files = Store::new(8, 1).unwrap();
        let first = files.save(&[1; 8]).unwrap();
        let repeat = first.clone();
        drop(first);
        assert!(files.save(&[2; 8]).is_err());
        let mut scratch = Vec::new();
        repeat.read(&mut scratch).unwrap();
        assert_eq!(scratch, [1; 8]);
        drop(repeat);
        let second = files.save(&[3; 8]).unwrap();
        assert_eq!(second.index, 0);
        access(&files.file, 0).unwrap().write_all(&[99]).unwrap();
        assert_eq!(
            second.read(&mut scratch).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(files.save(&[0; 9]).is_err());
    }
    #[test]
    fn disk_room_size_duration_and_live_latency_have_independent_limits() {
        assert_eq!(slots(FREE_MARGIN, 4, 120), 0);
        assert_eq!(slots(FREE_MARGIN + 5, 6, 120), 0);
        assert_eq!(slots(u64::MAX, MAX_BYTES as usize, 240), 1);
        assert_eq!(slots(u64::MAX, 1920 * 1080 * 3 / 2, 240), 240);
        let (mut live, rx) = Queue::new(false, Fps::new(60, 1));
        let image = picture(5);
        for _ in 0..2 {
            live.push(&image, true, None, Duration::ZERO).unwrap();
        }
        assert_eq!(
            live.push(&image, true, None, Duration::ZERO),
            Err(Failure::Blocked)
        );
        assert_eq!(rx.len(), 2);
        assert_eq!(live.report.saved_frames, 0);
        assert_eq!(live.report.queued_peak, 2);
        let (mut q, rx) = Queue::new(true, Fps::new(60, 1));
        for i in 0..240 {
            q.push(&image, i == 0, None, Duration::ZERO).unwrap();
        }
        assert_eq!(
            q.push(&image, false, None, Duration::ZERO),
            Err(Failure::Buffer)
        );
        assert_eq!(q.report.interruption, Some(Interruption::QueueFull));
        assert_eq!(rx.len(), 240);
        assert_eq!(q.report.file_peak_bytes, 0);
        for lang in [crate::text::Lang::Zh, crate::text::Lang::En] {
            assert_ne!(Failure::Buffer.label(lang), crate::text::en_finished(lang));
        }
    }

    #[test]
    fn spill_error_retains_the_valid_prefix_and_identifies_storage() {
        let (mut queue, rx) = Queue::new(true, Fps::default());
        queue.staging.soft = 0;
        for n in 0..4 {
            queue.push(&picture(n), true, None, Duration::ZERO).unwrap();
        }
        let before = rx.len();
        let different = Capture::Pixels(Arc::new(ColorImage::new([3, 7], Color32::RED)));
        assert_eq!(
            queue.push(&different, true, None, Duration::ZERO),
            Err(Failure::Buffer)
        );
        assert_eq!(queue.report.interruption, Some(Interruption::Storage));
        assert_eq!(
            queue.report.first_issue.as_deref(),
            Some("write InvalidData")
        );
        drop(queue);
        let prefix: Vec<_> = rx.into_iter().map(|v| v.bytes()).collect();
        assert_eq!(prefix.len(), before);
        for (n, bytes) in prefix.iter().enumerate() {
            assert_eq!(bytes[0], n as u8);
        }
    }

    #[test]
    fn repeated_frames_reuse_one_slot_and_keep_their_original_cutoff() {
        let (mut queue, rx) = Queue::new(true, Fps::default());
        queue.staging.soft = 0;
        for i in 0..4 {
            queue.push(&picture(i), true, None, Duration::ZERO).unwrap();
        }
        queue
            .push(&picture(3), false, Some(8000), Duration::ZERO)
            .unwrap();
        queue
            .push(&picture(4), true, Some(9600), Duration::ZERO)
            .unwrap();
        assert_eq!(queue.report.saved_frames, 2);
        drop(queue);
        let frames = rx.into_iter().collect::<Vec<_>>();
        assert_eq!(frames[3].bytes(), frames[4].bytes());
        assert_ne!(frames[3].bytes(), frames[5].bytes());
        assert_eq!(frames[4].cutoff, Some(8000));
        assert_eq!(frames[5].cutoff, Some(9600));
    }
}
