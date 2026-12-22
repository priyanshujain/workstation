use std::collections::BTreeMap;

use crate::snapshot::{Process, Snapshot};

pub(crate) const SHELLS: [&str; 9] = [
    "sh", "bash", "zsh", "fish", "dash", "ksh", "csh", "tcsh", "nu",
];
const WRAPPERS: [&str; 17] = [
    "time",
    "gtime",
    "env",
    "nice",
    "nohup",
    "timeout",
    "gtimeout",
    "coreutils",
    "xargs",
    "sudo",
    "doas",
    "caffeinate",
    "taskpolicy",
    "stdbuf",
    "script",
    "setsid",
    "arch",
];
const DEEPEST_CHAIN: usize = 64;

type Tools = BTreeMap<u32, Option<String>>;

pub fn attribute(current: &mut Snapshot, previous: Option<&Snapshot>) {
    name_owners(current, previous);
    let kept: Tools = current
        .processes
        .iter()
        .filter_map(|(&pid, process)| {
            let earlier = previous?.processes.get(&pid)?;
            (earlier.started_ns == process.started_ns && earlier.program == process.program)
                .then(|| (pid, earlier.tool.clone()))
        })
        .collect();
    let tools: Tools = current
        .processes
        .keys()
        .map(|&pid| (pid, tool(current, &kept, pid, DEEPEST_CHAIN)))
        .collect();
    for (pid, tool) in tools {
        if let Some(process) = current.processes.get_mut(&pid) {
            process.tool = tool;
        }
    }
}

fn name_owners(current: &mut Snapshot, previous: Option<&Snapshot>) {
    let mut leaders: BTreeMap<u64, &Process> = BTreeMap::new();
    for process in current.processes.values() {
        leaders
            .entry(process.group)
            .and_modify(|leader| {
                if process.started_ns < leader.started_ns {
                    *leader = process;
                }
            })
            .or_insert(process);
    }
    for (id, group) in &mut current.groups {
        let known = previous
            .and_then(|earlier| earlier.groups.get(id))
            .and_then(|earlier| earlier.owner.clone());
        group.owner = group.owner.take().or(known).or_else(|| {
            leaders
                .get(id)
                .map(|leader| leader.program.label().to_string())
        });
    }
}

fn tool(snapshot: &Snapshot, kept: &Tools, pid: u32, depth: usize) -> Option<String> {
    if let Some(tool) = kept.get(&pid) {
        return tool.clone();
    }
    let process = snapshot.processes.get(&pid)?;
    let owner = snapshot.groups.get(&process.group)?.owner.as_deref()?;
    let own = || {
        let belongs = process.program.component || process.program.label() == owner;
        (!belongs).then(|| process.program.label().to_string())
    };
    let parent = snapshot
        .processes
        .get(&process.parent)
        .filter(|parent| parent.group == process.group);
    let (Some(parent), Some(depth)) = (parent, depth.checked_sub(1)) else {
        return own();
    };
    let parents_tool = tool(snapshot, kept, process.parent, depth);
    let from_command_line =
        runs_commands(parent) && parents_tool.as_deref() == Some(parent.program.label());
    if process.process_group == parent.process_group && !from_command_line {
        return parents_tool;
    }
    own()
}

fn runs_commands(process: &Process) -> bool {
    let name = process.program.name.as_str();
    SHELLS.contains(&name) || WRAPPERS.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::{Group, Program};

    fn terminal(processes: &[(u32, u32, u32, &str)]) -> Snapshot {
        Snapshot {
            groups: [(7, Group::default())].into(),
            processes: processes
                .iter()
                .map(|&(pid, parent, process_group, name)| {
                    let process = Process {
                        started_ns: pid.into(),
                        parent,
                        process_group,
                        group: 7,
                        program: Program {
                            name: name.into(),
                            ..Program::default()
                        },
                        ..Process::default()
                    };
                    (pid, process)
                })
                .collect(),
            ..Snapshot::default()
        }
    }

    fn tool_of(snapshot: &Snapshot, pid: u32) -> Option<&str> {
        snapshot.processes[&pid].tool.as_deref()
    }

    #[test]
    fn a_build_started_by_an_agent_is_its_own_tool_with_all_its_compilers() {
        let mut snapshot = terminal(&[
            (10, 1, 10, "terminal"),
            (11, 10, 11, "zsh"),
            (12, 11, 12, "claude"),
            (13, 12, 12, "node"),
            (14, 12, 14, "zsh"),
            (15, 14, 14, "cargo"),
            (16, 15, 14, "rustc"),
            (17, 15, 14, "sh"),
            (18, 17, 14, "cc"),
        ]);
        attribute(&mut snapshot, None);

        assert_eq!(tool_of(&snapshot, 10), None);
        assert_eq!(tool_of(&snapshot, 12), Some("claude"));
        assert_eq!(tool_of(&snapshot, 13), Some("claude"));
        assert_eq!(tool_of(&snapshot, 14), Some("zsh"));
        for pid in 15..=18 {
            assert_eq!(tool_of(&snapshot, pid), Some("cargo"), "pid {pid}");
        }
    }

    #[test]
    fn a_wrapped_command_keeps_its_own_name() {
        let mut snapshot = terminal(&[
            (10, 1, 10, "terminal"),
            (11, 10, 11, "zsh"),
            (12, 11, 12, "time"),
            (13, 12, 12, "cargo"),
            (14, 13, 12, "xargs"),
            (15, 14, 12, "cc"),
        ]);
        attribute(&mut snapshot, None);

        for pid in 13..=15 {
            assert_eq!(tool_of(&snapshot, pid), Some("cargo"), "pid {pid}");
        }
    }

    #[test]
    fn an_orphan_keeps_its_tool_and_a_group_keeps_its_owner() {
        let mut before = terminal(&[
            (10, 1, 10, "terminal"),
            (11, 10, 11, "zsh"),
            (12, 11, 12, "make"),
            (13, 12, 12, "cc"),
        ]);
        attribute(&mut before, None);
        let mut after = terminal(&[(13, 1, 12, "cc"), (14, 13, 12, "as")]);
        attribute(&mut after, Some(&before));

        assert_eq!(tool_of(&after, 13), Some("make"));
        assert_eq!(tool_of(&after, 14), Some("make"));
        assert_eq!(after.groups[&7].owner.as_deref(), Some("terminal"));
    }
}
