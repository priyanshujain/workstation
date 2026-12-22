package main

import (
	"testing"
)

func bind(state string, sources ...string) container {
	made := container{State: state}
	for _, source := range sources {
		made.Mounts = append(made.Mounts, struct{ Type, Source string }{"bind", source})
	}
	return made
}

func TestASyncIsNeededByItsMostActiveContainer(t *testing.T) {
	project := session{name: "project", remote: "/home/me/project"}
	inner := session{name: "inner", remote: "/home/me/project/inner"}
	other := session{name: "other", remote: "/home/me/project-two"}
	sessions := []session{project, inner, other}
	for _, check := range []struct {
		name       string
		containers []container
		want       map[string]need
	}{
		{"nothing refers to it", []container{bind("running", "/srv/data")}, map[string]need{}},
		{"stopped", []container{bind("exited", "/home/me/project/src")}, map[string]need{"project": stopped}},
		{"created keeps it", []container{bind("exited", "/home/me/project"), bind("created", "/home/me/project/a")},
			map[string]need{"project": created}},
		{"running wins", []container{bind("running", "/home/me/project"), bind("created", "/home/me/project")},
			map[string]need{"project": running}},
		{"restarting still runs", []container{bind("restarting", "/home/me/project")}, map[string]need{"project": running}},
		{"the innermost sync serves a mount", []container{bind("running", "/home/me/project/inner/file")},
			map[string]need{"inner": running}},
		{"a similar name is another folder", []container{bind("running", "/home/me/project-two/x")},
			map[string]need{"other": running}},
	} {
		got := needs(check.containers, sessions)
		for _, mirror := range sessions {
			if got[mirror.name] != check.want[mirror.name] {
				t.Errorf("%s: %s is %d, want %d", check.name, mirror.name, got[mirror.name], check.want[mirror.name])
			}
		}
	}
}

func TestARequestStopsASyncFromBeingEndedOnOldFacts(t *testing.T) {
	holds = map[string]*hold{}
	before := versions()
	release := claim([]string{"a"})
	if _, _, ok := settling("a", before["a"]); ok {
		t.Fatal("settled a sync that a request uses")
	}
	release()
	if _, _, ok := settling("a", before["a"]); ok {
		t.Fatal("settled a sync on facts from before the request")
	}
	ctx, done, ok := settling("a", versions()["a"])
	if !ok {
		t.Fatal("an unused sync was not settled")
	}
	claim([]string{"a"})
	if ctx.Err() == nil {
		t.Fatal("a request did not interrupt the settling of its sync")
	}
	done()
}

func TestASyncWithUnsyncedChangesHasAProblem(t *testing.T) {
	remoteHost = "host"
	found, err := parseSessions([]byte(`[
		{"name": "host-1", "paused": false, "alpha": {"path": "/a"}, "beta": {"path": "/a"}},
		{"name": "host-2", "paused": true, "alpha": {"path": "/b"}, "beta": {"path": "/b"}, "conflicts": [{}, {}]},
		{"name": "host-3", "alpha": {"path": "/c"}, "beta": {"path": "/c", "transitionProblems": [{"path": "x"}]}},
		{"name": "host-4", "alpha": {"path": "/d"}, "beta": {"path": "/d"}, "lastError": "remote error"},
		{"name": "elsewhere-5", "alpha": {"path": "/e"}, "beta": {"path": "/e"}}
	]`))
	if err != nil {
		t.Fatal(err)
	}
	if len(found) != 4 {
		t.Fatalf("found %d syncs, want 4", len(found))
	}
	if found[0].problem != "" || found[0].paused || !found[1].paused {
		t.Errorf("a clean sync was misread: %+v", found)
	}
	for _, mirror := range found[1:] {
		if mirror.problem == "" {
			t.Errorf("%s hides its problem", mirror.name)
		}
	}
}
