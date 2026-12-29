//! Campaign ownership and conservative recovery.

use super::*;
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Debug)]
pub(super) struct WorkerBusy;

impl std::fmt::Display for WorkerBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("another campaign is active or has an interrupted worker lock")
    }
}

impl std::error::Error for WorkerBusy {}

#[derive(Serialize, Deserialize)]
pub(super) struct Owner {
    host: String,
    os: String,
    pid: u32,
    started: u64,
    campaign: String,
}

fn process_start(pid: u32) -> Option<u64> {
    let mut system = System::new();
    let pid = Pid::from_u32(pid);
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    system.process(pid).map(sysinfo::Process::start_time)
}

impl Owner {
    pub(super) fn current(campaign: &str) -> Result<Self> {
        let pid = std::process::id();
        Ok(Self {
            host: System::host_name().context("cannot identify local host")?,
            os: std::env::consts::OS.into(),
            pid,
            started: process_start(pid).context("cannot identify worker process")?,
            campaign: campaign.into(),
        })
    }

    pub(super) fn stopped(&self) -> bool {
        System::host_name().as_deref() == Some(self.host.as_str())
            && self.os == std::env::consts::OS
            && process_start(self.pid).is_none_or(|start| start != self.started)
    }
}

fn legacy_worker_directory(project: &Project) -> Result<PathBuf> {
    Ok(root(project)?.join("worker.lock"))
}

fn worker_file(project: &Project) -> Result<PathBuf> {
    Ok(root(project)?.join("worker-owner.json"))
}

fn owner_record(project: &Project) -> Result<(PathBuf, Owner)> {
    let primary = worker_file(project)?;
    let record = if primary.is_file() {
        primary
    } else {
        legacy_worker_directory(project)?.join("owner.json")
    };
    let owner = read(&record)?;
    Ok((record, owner))
}

pub(super) fn owns_campaign(project: &Project, id: &str) -> bool {
    owner_record(project).is_ok_and(|(_, owner)| owner.campaign == id)
}

pub(super) fn interrupted(project: &Project, id: &str) -> bool {
    owner_record(project).is_ok_and(|(_, owner)| owner.campaign == id && owner.stopped())
}

pub(super) fn acquire(project: &Project, id: &str) -> Result<Lock> {
    let path = worker_file(project)?;
    if legacy_worker_directory(project)?.exists() || root(project)?.join("recovery.lock").exists() {
        return Err(WorkerBusy.into());
    }
    if let Err(error) = publish(&path, &Owner::current(id)?) {
        if path.is_file() {
            return Err(WorkerBusy.into());
        }
        return Err(error);
    }
    Ok(Lock(path))
}

pub fn recover(project: &Project, id: &str) -> Result<()> {
    let directory = job(project, id)?;
    let guard = root(project)?.join("recovery.lock");
    fs::create_dir(&guard).context("another recovery is in progress")?;
    let _recovery = Lock(guard);
    let plan: Plan = read(&directory.join("plan.json"))?;
    let inputs_changed = current_inputs(project, &plan).is_err();
    let (owner_file, owner) =
        owner_record(project).context("recovery needs a recorded worker identity")?;
    ensure!(owner.campaign == id, "worker belongs to another campaign");
    ensure!(
        owner.stopped(),
        "worker is still running or was started from another host"
    );
    for number in 1..=plan.max_runs {
        let path = attempt_path(&directory, number);
        let reservation = directory.join(format!("reserved-{number}.json"));
        if reservation.is_file() && !path.is_file() {
            let record: Reservation = read(&reservation)?;
            let seconds = record.seconds();
            let settings = match record {
                Reservation::Recorded { settings, .. } => settings,
                Reservation::Legacy(_) => {
                    read(&directory.join(format!("intent-{number}.json"))).unwrap_or_default()
                }
            };
            publish(
                &path,
                &Attempt {
                    number,
                    settings,
                    run: None,
                    evidence: None,
                    error: Some("worker stopped before this trial completed".into()),
                    seconds,
                    records: BTreeMap::new(),
                    checkpoint: None,
                },
            )?;
        }
    }
    for marker in ["lock", "confirming"] {
        let path = directory.join(marker);
        if path.is_dir() {
            fs::remove_dir(path)?;
        }
    }
    let error = directory.join("worker-error.json");
    if error.is_file() {
        fs::remove_file(error)?;
    }
    if inputs_changed && !directory.join("stale.json").exists() {
        publish(&directory.join("stale.json"), &true)?;
    } else if !inputs_changed
        && !directory.join("search-complete.json").exists()
        && !directory.join("pause").exists()
    {
        publish(&directory.join("pause"), &true)?;
    }
    fs::remove_file(&owner_file)?;
    let legacy = legacy_worker_directory(project)?;
    if owner_file.parent() == Some(legacy.as_path()) {
        fs::remove_dir(legacy)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_preserves_charged_attempts_and_refuses_a_live_owner() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("indie.toml"),
            "[project]\nname = 'test'\ntop = 'test'\n",
        )
        .unwrap();
        let project = Project::load(temp.path()).unwrap();
        let plan = Plan {
            schema: 1,
            fingerprint: fingerprint(&input_files(&project).unwrap()).unwrap(),
            backend: "fixture".into(),
            max_runs: 6,
            max_seconds: 9000,
            candidates: vec![],
            verification: vec![],
        };
        create(&project, "night", &plan).unwrap();
        let directory = job(&project, "night").unwrap();
        let live = acquire(&project, "night").unwrap();
        assert!(
            recover(&project, "night")
                .unwrap_err()
                .to_string()
                .contains("still running")
        );
        drop(live);
        let stale = worker_file(&project).unwrap();
        let mut abandoned = Owner::current("night").unwrap();
        abandoned.started += 1;
        publish(&stale, &abandoned).unwrap();
        fs::create_dir(directory.join("lock")).unwrap();
        publish(&directory.join("reserved-1.json"), &120_u64).unwrap();
        assert_eq!(status(&project, "night").unwrap().state, "interrupted");
        recover(&project, "night").unwrap();
        let state = status(&project, "night").unwrap();
        assert_eq!(state.state, "paused");
        assert_eq!(state.used_runs, 1);
        assert_eq!(state.charged_seconds, 120);
        assert!(state.attempts[0].error.is_some());
        assert!(acquire(&project, "night").is_ok());
    }
}
