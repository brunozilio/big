use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;

const LINED_UP: Duration = Duration::from_millis(60);

#[derive(Debug, Default)]
struct Line {
    busy: usize,
    next: u64,
    waiting: BTreeSet<(u64, u64)>,
}

#[derive(Debug, Default)]
pub struct Gate {
    line: Mutex<Line>,
    moved: Notify,
}

#[derive(Debug)]
pub struct Pass(Arc<Gate>);

struct Waiting {
    gate: Arc<Gate>,
    place: Option<(u64, u64)>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(place) = self.place.take() {
            self.gate.line().waiting.remove(&place);
            self.gate.moved.notify_waiters();
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.0.line().busy -= 1;
        self.0.moved.notify_waiters();
    }
}

impl Gate {
    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lined_up(self: &Arc<Self>, risk: u64) -> Waiting {
        let mut line = self.line();
        line.next += 1;
        let place = (u64::MAX - risk, line.next);
        line.waiting.insert(place);
        Waiting { gate: Arc::clone(self), place: Some(place) }
    }

    pub async fn pass(self: &Arc<Self>, risk: u64, most: usize, hurried: bool) -> Pass {
        let mut waiting = self.lined_up(risk);
        if hurried {
            tokio::time::sleep(LINED_UP).await;
        }
        loop {
            let moved = self.moved.notified();
            tokio::pin!(moved);
            moved.as_mut().enable();
            {
                let mut line = self.line();
                if line.busy < most && line.waiting.first() == waiting.place.as_ref() {
                    if let Some(place) = waiting.place.take() {
                        line.waiting.remove(&place);
                    }
                    line.busy += 1;
                    drop(line);
                    self.moved.notify_waiters();
                    return Pass(Arc::clone(self));
                }
            }
            moved.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn who_risks_more_goes_first_and_who_gives_up_holds_nobody() {
        let gate = Arc::new(Gate::default());
        let first = gate.pass(0, 1, false).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut going = Vec::new();
        for risk in [1, 9, 5] {
            let (gate, order) = (Arc::clone(&gate), Arc::clone(&order));
            going.push(tokio::spawn(async move {
                let _pass = gate.pass(risk, 1, false).await;
                order.lock().expect("order").push(risk);
            }));
        }
        let gone = { let gate = Arc::clone(&gate); tokio::spawn(async move { drop(gate.pass(100, 1, false).await) }) };
        tokio::time::sleep(Duration::from_millis(50)).await;
        gone.abort();
        let _ = gone.await;
        drop(first);
        for one in going {
            one.await.expect("went");
        }
        assert_eq!(*order.lock().expect("order"), [9, 5, 1]);
    }
}
