//! One blocking worker per enabled filter. No device handles cross threads.
use hardware_adapter::driver::ColorControl;
use openme_model::{color_matrix, gamma_ramp, ColorStage::*, ColorStatus, UNIT};
use std::time::Instant;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::Duration,
};
pub(super) mod native;
type Matrix = [f32; 25];
type Ramp = [[u16; 256]; 3];
const FAILED: ColorStatus = ColorStatus {
    matrix: Unconfirmed,
    gamma: Unconfirmed,
};
const MISSING: ColorStatus = ColorStatus {
    matrix: Unavailable,
    gamma: Unavailable,
};
trait Device {
    type Target: Eq;
    fn matrix(&self) -> Option<Matrix>;
    fn set_matrix(&self, m: &Matrix) -> bool;
    fn target(&self) -> Option<Self::Target>;
    fn read(&self, target: &Self::Target) -> Option<Ramp>;
    fn set(&self, target: &Self::Target, r: &Ramp) -> bool;
}
fn near(a: &Matrix, b: &Matrix) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-5)
}
fn quantized(a: &Ramp, b: &Ramp) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(x, y)| x.abs_diff(*y) <= 257)
}
struct Owned<T> {
    base: T,
    last: T,
}
struct Session<D: Device> {
    io: D,
    matrix: Owned<Matrix>,
    lut: Option<(D::Target, Owned<Ramp>)>,
    blocked: bool,
    lost_restore: bool,
    epoch: Arc<AtomicU64>,
    generation: u64,
}
impl<D: Device> Session<D> {
    fn start(io: D, epoch: Arc<AtomicU64>, generation: u64) -> Option<Self> {
        let base = io.matrix()?;
        if !near(&base, &base) {
            return None;
        }
        Some(Self {
            io,
            matrix: Owned { base, last: base },
            lut: None,
            blocked: false,
            lost_restore: false,
            epoch,
            generation,
        })
    }
    fn current(&self) -> bool {
        self.generation == self.epoch.load(Ordering::Acquire)
    }
    fn restore_lut(&mut self) -> bool {
        let Some((target, owned)) = self.lut.take() else {
            return true;
        };
        if !self.current() || self.io.read(&target) != Some(owned.last) {
            return false;
        }
        owned.base == owned.last
            || (self.current()
                && self.io.set(&target, &owned.base)
                && self
                    .io
                    .read(&target)
                    .is_some_and(|r| quantized(&r, &owned.base)))
    }
    fn restore(&mut self) -> bool {
        let gamma = self.restore_lut();
        let m = &self.matrix;
        let restored = near(&m.last, &m.base)
            || (self.io.matrix().is_some_and(|r| near(&r, &m.last))
                && self.io.set_matrix(&m.base)
                && self.io.matrix().is_some_and(|r| near(&r, &m.base)));
        self.matrix.last = m.base; // A failed restore must not be retried on drop.
        gamma && restored && !self.lost_restore
    }
    fn update(&mut self, v: [i32; 7], deadline: Instant) -> ColorStatus {
        let Some(matrix) = color_matrix(v) else {
            return FAILED;
        };
        let Some(now) = self.io.matrix() else {
            return FAILED;
        };
        if Instant::now() >= deadline || !self.current() || !near(&now, &self.matrix.last) {
            return FAILED;
        }
        if !near(&now, &matrix) {
            if !self.io.set_matrix(&matrix) {
                self.lost_restore |= !self
                    .io
                    .matrix()
                    .is_some_and(|r| near(&r, &self.matrix.last));
                return FAILED;
            }
            self.matrix.last = matrix;
            if !self.io.matrix().is_some_and(|x| near(&x, &matrix)) {
                return FAILED;
            }
        }
        let gamma = if self.blocked {
            Unconfirmed
        } else {
            self.gamma(v[3], deadline)
        };
        if gamma == Unconfirmed {
            self.blocked = true;
        }
        ColorStatus {
            matrix: Confirmed,
            gamma,
        }
    }
    fn gamma(&mut self, g: i32, deadline: Instant) -> openme_model::ColorStage {
        let Some(target) = self.io.target() else {
            self.lost_restore |= self.lut.take().is_some();
            return Unavailable;
        };
        if self.lut.as_ref().is_some_and(|(t, _)| *t != target) || !self.current() {
            self.lost_restore |= self.lut.take().is_some();
            return Unconfirmed;
        }
        if g == UNIT {
            if self.restore_lut() {
                return Off;
            }
            self.lost_restore = true;
            return Unconfirmed;
        }
        let Some(desired) = gamma_ramp(g) else {
            return Unconfirmed;
        };
        let Some(now) = self.io.read(&target) else {
            return Unconfirmed;
        };
        if self.lut.as_ref().is_some_and(|(_, o)| o.last != now) {
            self.lost_restore |= self.lut.take().is_some();
            return Unconfirmed;
        }
        if !quantized(&now, &desired) {
            if Instant::now() >= deadline || !self.current() {
                return Unconfirmed;
            }
            if !self.io.set(&target, &desired) {
                self.lost_restore |= self.io.read(&target) != Some(now);
                return Unconfirmed;
            }
            let Some(read) = self.io.read(&target).filter(|r| quantized(r, &desired)) else {
                self.lut = None;
                self.lost_restore = true;
                return Unconfirmed;
            };
            let base = self.lut.as_ref().map_or(now, |(_, o)| o.base);
            self.lut = Some((target, Owned { base, last: read }));
        }
        Confirmed
    }
}
impl<D: Device> Drop for Session<D> {
    fn drop(&mut self) {
        self.restore();
    }
}
enum Job {
    Apply([i32; 7], u64, Instant, mpsc::Sender<(ColorStatus, bool)>),
    Reset(u64),
    Stop(mpsc::Sender<(ColorStatus, bool)>),
}
struct Worker {
    tx: mpsc::Sender<Job>,
    handle: thread::JoinHandle<()>,
}
#[derive(Default)]
pub(super) struct ColorEngine {
    restore_unconfirmed: bool,
    worker: Option<Worker>,
    epoch: Arc<AtomicU64>,
    retiring: Option<thread::JoinHandle<()>>,
}
const LIMIT: Duration = Duration::from_secs(2);
impl ColorEngine {
    fn launch<D: Device + 'static>(
        &mut self,
        open: impl FnOnce() -> Result<D, ColorStatus> + Send + 'static,
    ) -> bool {
        let (tx, rx) = mpsc::channel();
        let epoch = self.epoch.clone();
        let generation = epoch.load(Ordering::Acquire);
        let Ok(handle) = thread::Builder::new().spawn(move || {
            let mut session =
                open().and_then(|io| Session::start(io, epoch, generation).ok_or(FAILED));
            while let Ok(job) = rx.recv() {
                match job {
                    Job::Apply(v, g, deadline, reply) => {
                        let result = match &mut session {
                            Ok(s) if g == s.generation => s.update(v, deadline),
                            Ok(_) => FAILED,
                            Err(e) => *e,
                        };
                        if result.matrix != Confirmed {
                            // Report cleanup before retiring a failed worker. A missing
                            // worker alone cannot prove the previous colour was restored.
                            let restored = session.as_mut().map_or(true, |s| s.restore());
                            drop(session);
                            let _ = reply.send((result, restored));
                            return;
                        }
                        if reply.send((result, true)).is_err() {
                            break;
                        }
                    }
                    Job::Reset(g) => {
                        if let Ok(s) = &mut session {
                            s.lost_restore |= s.lut.take().is_some();
                            s.blocked = false;
                            s.generation = g;
                        }
                    }
                    Job::Stop(reply) => {
                        let ok = session.as_mut().is_ok_and(|s| s.restore());
                        drop(session);
                        let _ = reply.send((if ok { ColorStatus::default() } else { FAILED }, ok));
                        return;
                    }
                }
            }
        }) else {
            return false;
        };
        self.worker = Some(Worker { tx, handle });
        true
    }
    fn submit<D: Device + 'static>(
        &mut self,
        v: Option<[i32; 7]>,
        open: impl FnOnce() -> Result<D, ColorStatus> + Send + 'static,
    ) -> ColorStatus {
        if let Some(h) = self.retiring.take() {
            if !h.is_finished() {
                self.retiring = Some(h);
                return FAILED;
            }
            let _ = h.join();
        }
        if self.worker.is_none() {
            if v.is_none() {
                return if self.restore_unconfirmed {
                    FAILED
                } else {
                    ColorStatus::default()
                };
            }
            if !self.launch(open) {
                return FAILED;
            }
        }
        let (tx, rx) = mpsc::channel();
        let job = match v {
            Some(v) => Job::Apply(
                v,
                self.epoch.load(Ordering::Acquire),
                Instant::now() + LIMIT,
                tx,
            ),
            None => Job::Stop(tx),
        };
        let w = self.worker.as_ref().unwrap();
        let result =
            w.tx.send(job)
                .ok()
                .and_then(|_| rx.recv_timeout(LIMIT).ok());
        // A lost stop reply or worker timeout is not an acknowledged restore.
        self.restore_unconfirmed |= !result.is_some_and(|(_, restored)| restored);
        let result = result.map(|(status, _)| status);
        if result.is_none_or(|s| s.matrix != Confirmed) {
            let Worker { tx, handle } = self.worker.take().unwrap();
            drop(tx);
            if result.is_some() || handle.is_finished() {
                let _ = handle.join();
            } else {
                self.retiring = Some(handle);
            }
        }
        if v.is_none() && self.restore_unconfirmed {
            FAILED
        } else {
            result.unwrap_or(FAILED)
        }
    }
}
impl ColorControl for ColorEngine {
    fn active(&self) -> bool {
        self.worker.is_some()
    }
    fn settled(&self) -> bool {
        self.retiring.as_ref().is_none_or(|h| h.is_finished()) && !self.restore_unconfirmed
    }
    fn apply(&mut self, v: Option<[i32; 7]>) -> ColorStatus {
        self.submit(v, native::Native::open)
    }
    fn invalidate(&mut self) {
        let g = self.epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        if let Some(w) = &self.worker {
            let _ = w.tx.send(Job::Reset(g));
        }
    }
}
impl Drop for ColorEngine {
    fn drop(&mut self) {
        let _ = self.apply(None);
        if let Some(h) = self.retiring.take() {
            let _ = h.join();
        }
    }
}
#[cfg(test)]
mod tests;
