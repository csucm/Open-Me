use super::*;
use std::sync::Mutex;
const V: [i32; 7] = [5500, UNIT, UNIT, 3520, UNIT, UNIT, UNIT];
#[derive(Clone)]
struct Fake(Arc<Mutex<State>>);
struct State {
    matrix: Matrix,
    ramp: Ramp,
    target: Option<u8>,
    writes: [usize; 2],
    bad: bool,
    owner: Option<thread::ThreadId>,
}
impl Fake {
    fn new(target: Option<u8>) -> Self {
        Self(Arc::new(Mutex::new(State {
            matrix: color_matrix([6500, UNIT, UNIT, UNIT, UNIT, UNIT, UNIT]).unwrap(),
            ramp: gamma_ramp(UNIT).unwrap(),
            writes: [0; 2],
            target,
            bad: false,
            owner: None,
        })))
    }
    fn apply(&self, e: &mut ColorEngine, v: [i32; 7]) -> ColorStatus {
        let d = self.clone();
        e.submit(Some(v), move || Ok(d))
    }
}
impl Device for Fake {
    type Target = u8;
    fn target(&self) -> Option<u8> {
        self.0.lock().unwrap().target
    }
    fn matrix(&self) -> Option<Matrix> {
        let mut s = self.0.lock().unwrap();
        let id = thread::current().id();
        assert_eq!(*s.owner.get_or_insert(id), id);
        Some(s.matrix)
    }
    fn set_matrix(&self, m: &Matrix) -> bool {
        let mut s = self.0.lock().unwrap();
        s.matrix = *m;
        s.writes[0] += 1;
        true
    }
    fn read(&self, t: &u8) -> Option<Ramp> {
        let s = self.0.lock().unwrap();
        (s.target == Some(*t)).then_some(s.ramp)
    }
    fn set(&self, t: &u8, r: &Ramp) -> bool {
        let mut s = self.0.lock().unwrap();
        assert_eq!(s.target, Some(*t));
        s.writes[1] += 1;
        s.ramp = *r;
        if s.bad {
            s.ramp[2][100] = 0;
        }
        true
    }
}
#[test]
fn expired_or_revoked_job_cannot_write() {
    let f = Fake::new(Some(1));
    let epoch = Arc::new(AtomicU64::new(0));
    let mut s = Session::start(f.clone(), epoch.clone(), 0).unwrap();
    assert_eq!(s.update(V, Instant::now()), FAILED);
    epoch.store(1, Ordering::Release);
    assert_eq!(s.update(V, Instant::now() + LIMIT), FAILED);
    assert_eq!(f.0.lock().unwrap().writes, [0, 0]);
}
#[test]
fn one_owner_restores_both_channels_and_never_writes_a_virtual_lut() {
    for t in [None, Some(1)] {
        let f = Fake::new(t);
        let mut e = ColorEngine::default();
        let base = f.0.lock().unwrap().matrix;
        let n = usize::from(t.is_some());
        for _ in 0..2 {
            let status = f.apply(&mut e, V);
            assert_eq!(status.matrix, Confirmed);
            assert_eq!(
                status.gamma,
                if t.is_some() { Confirmed } else { Unavailable }
            );
        }
        assert_eq!(f.0.lock().unwrap().writes, [1, n]);
        assert_eq!(e.apply(None), ColorStatus::default());
        assert!(e.worker.is_none() && e.retiring.is_none());
        let s = f.0.lock().unwrap();
        assert_eq!(s.writes, [2, 2 * n]);
        assert_eq!(s.matrix, base);
        assert_eq!(s.ramp, gamma_ramp(UNIT).unwrap());
    }
}
#[test]
fn unit_gamma_and_topology_reset_do_not_replay_old_ramp() {
    let f = Fake::new(Some(1));
    let mut e = ColorEngine::default();
    let mut unit = V;
    unit[3] = UNIT;
    assert_eq!(f.apply(&mut e, unit).gamma, Off);
    assert_eq!(f.0.lock().unwrap().writes[1], 0);
    assert_eq!(f.apply(&mut e, V).gamma, Confirmed);
    e.invalidate();
    f.0.lock().unwrap().target = Some(2);
    assert_eq!(e.apply(None), FAILED);
    assert!(!e.settled());
    drop(e);
    assert_eq!(f.0.lock().unwrap().writes[1], 1);
}
#[test]
fn failed_readback_stops_writes_and_external_owner_is_not_overridden() {
    let f = Fake::new(Some(1));
    let mut e = ColorEngine::default();
    f.0.lock().unwrap().bad = true;
    for _ in 0..2 {
        assert_eq!(f.apply(&mut e, V).gamma, Unconfirmed);
    }
    f.0.lock().unwrap().matrix[0] = 0.8;
    assert_eq!(f.apply(&mut e, V), FAILED);
    assert!(e.worker.is_none() && !e.settled());
    assert_eq!(e.apply(None), FAILED);
    assert_eq!(f.0.lock().unwrap().writes, [1, 1]);
}
#[test]
fn lut_takeover_and_missing_matrix_are_fail_closed() {
    let f = Fake::new(Some(1));
    let mut e = ColorEngine::default();
    assert_eq!(e.submit::<Fake>(Some(V), || Err(MISSING)), MISSING);
    assert!(e.worker.is_none());
    assert_eq!(f.apply(&mut e, V).gamma, Confirmed);
    f.0.lock().unwrap().ramp[0][200] = 0;
    assert_eq!(e.apply(None), FAILED);
    assert!(!e.settled());
    assert_eq!(e.apply(None), FAILED);
    assert_eq!(f.0.lock().unwrap().writes, [2, 1]);
}
