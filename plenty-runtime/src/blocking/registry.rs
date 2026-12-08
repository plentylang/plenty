//! All job identities and transitions are serialized by the pool's short-lived
//! registry lock. A running invocation retains its slot after its waiter leaves.
use super::{Call, Cancel, Error, Limits, Outcome};
use crate::memory;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Owner {
    pub attachment: u64,
    pub actor: u64,
    pub incarnation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct JobId {
    pub index: usize,
    pub generation: u64,
}

pub(super) struct Run {
    pub id: JobId,
    pub call: Call,
    pub token: Cancel,
    pub deadline: u64,
}

enum Phase {
    Queued(Call),
    Running,
    Finished,
}

struct Job {
    id: JobId,
    owner: Owner,
    home: i64,
    wake: Option<std::os::fd::OwnedFd>,
    format: usize,
    deadline: u64,
    token: Cancel,
    phase: Phase,
    waiter: bool,
    outcome: Option<Outcome>,
    notified: bool,
    delivered: bool,
    claiming: bool,
}

pub(super) struct Registry {
    jobs: Vec<Option<Job>>,
    next: u64,
    pub closed: bool,
}

impl Registry {
    pub fn new(limits: Limits) -> Result<Self, Error> {
        let mut jobs = Vec::new();
        memory::try_reserve(&mut jobs, limits.jobs)?;
        jobs.resize_with(limits.jobs, || None);
        Ok(Self {
            jobs,
            next: 1,
            closed: false,
        })
    }

    pub fn submit(
        &mut self,
        call: Call,
        token: Cancel,
        owner: Owner,
        home: i64,
        wake: Option<std::os::fd::OwnedFd>,
        format: usize,
        deadline: u64,
        now: u64,
    ) -> Result<JobId, Error> {
        if self.closed {
            return Err(Error::Closed);
        }
        if now >= deadline {
            return Err(Error::TimedOut);
        }
        let index = self
            .jobs
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let generation = self.next;
        if generation > i64::MAX as u64 {
            return Err(Error::Capacity);
        }
        self.next += 1;
        let id = JobId { index, generation };
        self.jobs[index] = Some(Job {
            id,
            owner,
            home,
            wake,
            format,
            deadline,
            token,
            phase: Phase::Queued(call),
            waiter: true,
            outcome: None,
            notified: false,
            delivered: false,
            claiming: false,
        });
        Ok(id)
    }

    // Earliest admission first, independent of physical slot reuse.
    pub fn start(&mut self, now: u64) -> Option<Run> {
        let job = self
            .jobs
            .iter_mut()
            .flatten()
            .filter(|j| matches!(j.phase, Phase::Queued(_)) && now < j.deadline)
            .min_by_key(|j| j.id.generation)?;
        let Phase::Queued(call) = std::mem::replace(&mut job.phase, Phase::Running) else {
            unreachable!()
        };
        Some(Run {
            id: job.id,
            call,
            token: job.token.share(),
            deadline: job.deadline,
        })
    }

    pub fn finish(&mut self, id: JobId, outcome: Outcome, now: u64) {
        let slot = &mut self.jobs[id.index];
        let job = slot.as_mut().expect("running job owns a slot");
        assert_eq!(job.id, id);
        job.phase = Phase::Finished;
        if !job.waiter {
            if !job.claiming {
                *slot = None;
            }
        } else if job.outcome.is_none() {
            job.signal();
            job.outcome = Some(if now >= job.deadline {
                Err(Error::TimedOut)
            } else {
                outcome
            });
        }
    }

    fn terminate(job: &mut Job, reason: Error) {
        if job.outcome.is_some() || !job.waiter {
            return;
        }
        job.token.signal();
        if matches!(job.phase, Phase::Queued(_)) {
            job.phase = Phase::Finished;
        }
        job.signal();
        job.outcome = Some(Err(reason));
    }

    pub fn expire(&mut self, now: u64) -> (Option<u64>, bool) {
        let mut expired = false;
        let mut earliest = None;
        for job in self
            .jobs
            .iter_mut()
            .flatten()
            .filter(|j| j.waiter && j.outcome.is_none())
        {
            if now >= job.deadline {
                Self::terminate(job, Error::TimedOut);
                expired = true;
            } else {
                earliest = Some(earliest.map_or(job.deadline, |n: u64| n.min(job.deadline)));
            }
        }
        (earliest, expired)
    }

    pub fn close(&mut self, cancel: bool) {
        self.closed = true;
        if cancel {
            for job in self.jobs.iter_mut().flatten() {
                Self::terminate(job, Error::Cancelled);
            }
        }
    }

    fn match_slot(
        &mut self,
        owner: Owner,
        id: JobId,
        format: usize,
    ) -> Result<&mut Option<Job>, Error> {
        self.jobs
            .get_mut(id.index)
            .filter(|s| {
                s.as_ref().is_some_and(|j| {
                    j.waiter && j.owner == owner && j.id == id && j.format == format
                })
            })
            .ok_or(Error::InvalidJob)
    }

    fn remove_waiter(slot: &mut Option<Job>) {
        let job = slot.as_mut().unwrap();
        if matches!(job.phase, Phase::Running) {
            job.waiter = false;
            job.outcome = None;
            job.token.signal();
        } else {
            *slot = None;
        }
    }

    pub fn begin_take(
        &mut self,
        owner: Owner,
        id: JobId,
        format: usize,
    ) -> Result<Option<Outcome>, Error> {
        let job = self.match_slot(owner, id, format)?.as_mut().unwrap();
        let outcome = job.outcome.take();
        if outcome.is_some() {
            job.waiter = false;
            job.claiming = true;
        }
        Ok(outcome)
    }

    pub fn end_take(&mut self, id: JobId) {
        let slot = &mut self.jobs[id.index];
        let job = slot.as_mut().expect("claim retained the slot");
        assert!(job.id == id && job.claiming);
        job.claiming = false;
        if matches!(job.phase, Phase::Finished) {
            *slot = None;
        }
    }

    pub fn abandon(&mut self, owner: Owner, id: JobId, format: usize) -> Result<(), Error> {
        Self::remove_waiter(self.match_slot(owner, id, format)?);
        Ok(())
    }

    pub fn retire(&mut self, owner: impl Fn(Owner) -> bool) {
        for slot in &mut self.jobs {
            if slot.as_ref().is_some_and(|j| j.waiter && owner(j.owner)) {
                Self::remove_waiter(slot);
            }
        }
    }

    pub fn notice(&mut self, home: i64) -> Option<(Owner, JobId)> {
        let job = self
            .jobs
            .iter_mut()
            .flatten()
            .find(|j| j.home == home && j.waiter && j.outcome.is_some() && !j.notified)?;
        job.notified = true;
        Some((job.owner, job.id))
    }

    pub fn free(&self) -> usize {
        self.jobs.iter().filter(|j| j.is_none()).count()
    }

    pub fn drained(&self) -> bool {
        self.jobs
            .iter()
            .flatten()
            .all(|j| matches!(j.phase, Phase::Finished))
    }
}

impl Job {
    fn signal(&self) {
        use std::os::fd::AsRawFd;
        if let Some(fd) = &self.wake {
            super::wake::signal(fd.as_raw_fd());
        }
    }
}

impl Registry {
    pub fn locate(&self, generation: u64) -> Result<JobId, Error> {
        self.jobs
            .iter()
            .flatten()
            .find(|job| job.id.generation == generation)
            .map(|job| job.id)
            .ok_or(Error::InvalidJob)
    }

    pub fn owner(&self, id: JobId) -> Owner {
        self.jobs[id.index].as_ref().unwrap().owner
    }

    pub fn inspect(
        &mut self,
        owner: Owner,
        id: JobId,
        format: usize,
    ) -> Result<Option<&Outcome>, Error> {
        Ok(self
            .match_slot(owner, id, format)?
            .as_ref()
            .unwrap()
            .outcome
            .as_ref())
    }
}

impl Registry {
    pub fn mail(&mut self, owner: Owner, consume: bool) -> Option<JobId> {
        let job = self
            .jobs
            .iter_mut()
            .flatten()
            .find(|job| job.owner == owner && job.waiter && job.notified && !job.delivered)?;
        if consume {
            job.delivered = true;
        }
        Some(job.id)
    }
}
