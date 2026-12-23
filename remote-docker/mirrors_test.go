package main

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func fakeMutagen(t *testing.T, sessions string) func() []string {
	folder := t.TempDir()
	calls := filepath.Join(folder, "calls")
	script := "#!/bin/sh\nif [ \"$2\" = list ]; then cat <<'END'\n" + sessions + "\nEND\nelse echo \"$2\" >> '" + calls + "'; fi\n"
	if err := os.WriteFile(filepath.Join(folder, "mutagen"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", folder+":/usr/bin:/bin")
	return func() []string {
		done, _ := os.ReadFile(calls)
		os.Remove(calls)
		return strings.Fields(string(done))
	}
}

func fakeEngine(t *testing.T, answer http.HandlerFunc) {
	folder, err := os.MkdirTemp("/tmp", "engine")
	if err != nil {
		t.Fatal(err)
	}
	upstreamPath = filepath.Join(folder, "sock")
	listener, err := net.Listen("unix", upstreamPath)
	if err != nil {
		t.Fatal(err)
	}
	server := &http.Server{Handler: answer}
	go server.Serve(listener)
	t.Cleanup(func() {
		server.Close()
		upstream.CloseIdleConnections()
		os.RemoveAll(folder)
	})
}

func TestASyncEndsOnlyLongAfterItsFolderLeftTheMac(t *testing.T) {
	remoteHost, mirrorPrefix = "host", "/home/me/.docker-mirror"
	holds = map[string]*hold{}
	folder := filepath.Join(t.TempDir(), "project")
	calls := fakeMutagen(t, `[{"name": "host-1", "alpha": {"path": "`+folder+`"}, "beta": {"path": "`+folder+`"}}]`)
	var containers []container
	fakeEngine(t, func(w http.ResponseWriter, _ *http.Request) { json.NewEncoder(w).Encode(containers) })
	goneLongAgo := func() { holds["host-1"].missingSince = time.Now().Add(-2 * goneFor) }

	if err := os.Mkdir(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	settleMirrors()
	goneLongAgo()
	settleMirrors()
	if done := calls(); slices.Contains(done, "terminate") || !slices.Contains(done, "pause") {
		t.Fatalf("a folder on the Mac without containers led to %v", done)
	}

	os.Remove(folder)
	containers = []container{bind("running", folder)}
	goneLongAgo()
	settleMirrors()
	if done := calls(); len(done) > 0 {
		t.Fatalf("a missing folder that a container uses led to %v", done)
	}

	containers = nil
	settleMirrors()
	if done := calls(); len(done) > 0 {
		t.Fatalf("a folder missing for a moment led to %v", done)
	}
	goneLongAgo()
	settleMirrors()
	if done := calls(); !slices.Equal(done, []string{"terminate"}) {
		t.Fatalf("a folder that left the Mac led to %v", done)
	}
}

func TestOnlyAnUnknownContainerNeedsNoSync(t *testing.T) {
	status := http.StatusNotFound
	fakeEngine(t, func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(status) })
	if _, err := boundFolders(context.Background(), "x"); err != nil {
		t.Errorf("an unknown container failed: %v", err)
	}
	status = http.StatusInternalServerError
	if _, err := boundFolders(context.Background(), "x"); err == nil {
		t.Error("a failing engine was taken for a container without folders")
	}
	upstreamPath = filepath.Join(t.TempDir(), "none")
	upstream.CloseIdleConnections()
	ctx, cancel := context.WithTimeout(context.Background(), 500*time.Millisecond)
	defer cancel()
	if _, err := boundFolders(ctx, "x"); err == nil {
		t.Error("a lost connection was taken for a container without folders")
	}
}

func TestAContainerGoesOnWhenItsFolderLeftTheMac(t *testing.T) {
	remoteHost = "host"
	holds = map[string]*hold{}
	folder := filepath.Join(t.TempDir(), "project")
	failing := filepath.Join(t.TempDir(), "mutagen")
	os.WriteFile(failing, []byte("#!/bin/sh\n[ \"$2\" = list ] && echo '[]' && exit 0\nexit 1\n"), 0o755)
	t.Setenv("PATH", filepath.Dir(failing)+":/usr/bin:/bin")
	mirror := session{name: "host-1", local: folder, remote: folder}
	if err := useMirror(context.Background(), mirror); err != nil {
		t.Errorf("a folder that is gone stopped its container: %v", err)
	}
	os.Mkdir(folder, 0o755)
	if err := useMirror(context.Background(), mirror); err == nil {
		t.Error("a folder that exists and cannot sync was ignored")
	}
}

func TestOnlyTheCopiedHomeIsClosed(t *testing.T) {
	folder := t.TempDir()
	home = filepath.Join(folder, "it's me")
	os.Mkdir(home, 0o755)
	mode := func(actualHome string) os.FileMode {
		command := exec.Command("sh", "-c", closeHome())
		command.Env = []string{"HOME=" + actualHome, "PATH=/usr/bin:/bin"}
		if output, err := command.CombinedOutput(); err != nil {
			t.Fatalf("%v: %s", err, output)
		}
		info, _ := os.Stat(home)
		return info.Mode().Perm()
	}
	if found := mode(home); found != 0o755 {
		t.Errorf("the account's own home became %o", found)
	}
	if found := mode("/home/other"); found != 0o700 {
		t.Errorf("the copied home is %o", found)
	}
}

func bind(state string, sources ...string) container {
	made := container{State: state}
	for _, source := range sources {
		made.Mounts = append(made.Mounts, mount{"bind", source})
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
