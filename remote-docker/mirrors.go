package main

import (
	"context"
	"crypto/sha1"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	settleEvery     = 10 * time.Minute
	keepUnusedFor   = 10 * time.Minute
	eventsGather    = 500 * time.Millisecond
	retryAfter      = 2 * time.Minute
	longestFlush    = 10 * time.Minute
	sessionLabel    = "docker-project=true"
	sessionTemplate = `{{json .}}`
)

type session struct {
	name, local, remote string
	paused              bool
	problem             string
}

type container struct {
	State  string
	Mounts []struct{ Type, Source string }
}

type need int

const (
	unused need = iota
	stopped
	created
	running
)

func sessionName(local string) string {
	sum := sha1.Sum([]byte(local))
	return remoteHost + "-" + hex.EncodeToString(sum[:])[:12]
}

func listSessions() ([]session, error) {
	output, err := exec.Command("mutagen", "sync", "list", "--label-selector", sessionLabel,
		"--template", sessionTemplate).Output()
	if err != nil {
		var failed *exec.ExitError
		if errors.As(err, &failed) {
			return nil, fmt.Errorf("mutagen sync list: %s", strings.TrimSpace(string(failed.Stderr)))
		}
		return nil, fmt.Errorf("mutagen sync list: %w", err)
	}
	return parseSessions(output)
}

func parseSessions(output []byte) ([]session, error) {
	type endpoint struct {
		Path               string
		TransitionProblems []json.RawMessage
	}
	var listed []struct {
		Name, LastError string
		Paused          bool
		Alpha, Beta     endpoint
		Conflicts       []json.RawMessage
	}
	if err := json.Unmarshal(output, &listed); err != nil {
		return nil, fmt.Errorf("mutagen sync list: %w", err)
	}
	var found []session
	for _, entry := range listed {
		if !strings.HasPrefix(entry.Name, remoteHost+"-") {
			continue
		}
		problem := entry.LastError
		if len(entry.Alpha.TransitionProblems)+len(entry.Beta.TransitionProblems) > 0 {
			problem = "some files could not be written"
		}
		if len(entry.Conflicts) > 0 {
			problem = fmt.Sprintf("%d conflicts", len(entry.Conflicts))
		}
		found = append(found, session{entry.Name, entry.Alpha.Path, entry.Beta.Path, entry.Paused, problem})
	}
	return found, nil
}

func covering(source string, sessions []session) (session, bool) {
	var best session
	found := false
	for _, candidate := range sessions {
		inside := source == candidate.remote || strings.HasPrefix(source, candidate.remote+"/")
		if inside && (!found || len(candidate.remote) > len(best.remote)) {
			best, found = candidate, true
		}
	}
	return best, found
}

func needs(containers []container, sessions []session) map[string]need {
	needed := map[string]need{}
	for _, container := range containers {
		wanted := stopped
		switch container.State {
		case "running", "paused", "restarting":
			wanted = running
		case "created":
			wanted = created
		}
		for _, mount := range container.Mounts {
			if mount.Type != "bind" {
				continue
			}
			if mirror, ok := covering(mount.Source, sessions); ok {
				needed[mirror.name] = max(needed[mirror.name], wanted)
			}
		}
	}
	return needed
}

type hold struct {
	work        sync.Mutex
	claims      int
	version     int
	interrupt   context.CancelFunc
	unusedSince time.Time
	logged      string
}

var (
	holdLock sync.Mutex
	holds    = map[string]*hold{}
	wake     = make(chan struct{}, 1)
)

func holdOf(name string) *hold {
	if holds[name] == nil {
		holds[name] = &hold{}
	}
	return holds[name]
}

func claim(names []string) func() {
	holdLock.Lock()
	defer holdLock.Unlock()
	for _, name := range names {
		held := holdOf(name)
		held.claims++
		held.version++
		if held.interrupt != nil {
			held.interrupt()
		}
	}
	return sync.OnceFunc(func() {
		holdLock.Lock()
		for _, name := range names {
			held := holdOf(name)
			held.claims--
			held.version++
		}
		holdLock.Unlock()
		wakeSettler()
	})
}

func versions() map[string]int {
	holdLock.Lock()
	defer holdLock.Unlock()
	seen := map[string]int{}
	for name, held := range holds {
		seen[name] = held.version
	}
	return seen
}

func settling(name string, version int) (context.Context, func(), bool) {
	holdLock.Lock()
	held := holdOf(name)
	holdLock.Unlock()
	if !held.work.TryLock() {
		return nil, nil, false
	}
	holdLock.Lock()
	defer holdLock.Unlock()
	if held.claims > 0 || held.version != version {
		held.work.Unlock()
		return nil, nil, false
	}
	ctx, cancel := context.WithTimeout(context.Background(), longestFlush)
	held.interrupt = cancel
	return ctx, func() {
		holdLock.Lock()
		held.interrupt = nil
		holdLock.Unlock()
		cancel()
		held.work.Unlock()
	}, true
}

func wakeSettler() {
	select {
	case wake <- struct{}{}:
	default:
	}
}

func superviseMirrors() {
	waitForFileSync()
	for {
		next := settleMirrors()
		select {
		case <-wake:
			time.Sleep(eventsGather)
		case <-time.After(next):
		}
	}
}

func settleMirrors() time.Duration {
	next := settleEvery
	seen := versions()
	sessions, err := listSessions()
	if err != nil {
		log.Print(err)
		return next
	}
	var kept []session
	for _, mirror := range sessions {
		if exists(mirror.local) && !isSocket(mirror.local) {
			kept = append(kept, mirror)
			continue
		}
		if _, done, ok := settling(mirror.name, seen[mirror.name]); ok {
			dropMirror(mirror)
			done()
		}
	}
	var containers []container
	if err := getJSON("/containers/json?all=1", &containers); err != nil {
		return next
	}
	needed := needs(containers, kept)
	var group sync.WaitGroup
	var failed atomic.Bool
	for _, mirror := range kept {
		ctx, done, ok := settling(mirror.name, seen[mirror.name])
		if !ok {
			continue
		}
		left := graceLeft(mirror, needed[mirror.name])
		if left > 0 {
			next = min(next, left)
		}
		group.Go(func() {
			defer done()
			err := settle(ctx, mirror, needed[mirror.name], left <= 0)
			report(ctx, mirror, err)
			if err != nil {
				failed.Store(true)
			}
		})
	}
	group.Wait()
	if failed.Load() {
		next = min(next, retryAfter)
	}
	return next
}

func graceLeft(mirror session, wanted need) time.Duration {
	holdLock.Lock()
	defer holdLock.Unlock()
	held := holdOf(mirror.name)
	if wanted != unused {
		held.unusedSince = time.Time{}
		return 0
	}
	if held.unusedSince.IsZero() {
		held.unusedSince = time.Now()
	}
	return keepUnusedFor - time.Since(held.unusedSince)
}

func settle(ctx context.Context, mirror session, wanted need, graceOver bool) error {
	switch wanted {
	case created:
		return nil
	case running:
		if mirror.paused {
			return runFor(ctx, "mutagen", "sync", "resume", mirror.name)
		}
		return nil
	}
	if !mirror.paused {
		if err := flushAll(ctx, mirror.name); err != nil {
			return err
		}
		if err := runFor(ctx, "mutagen", "sync", "pause", mirror.name); err != nil {
			return err
		}
		log.Printf("paused %s, no running container uses it", mirror.local)
	}
	if wanted == unused && graceOver && !isCopy(mirror.remote) {
		if err := runFor(ctx, "mutagen", "sync", "terminate", mirror.name); err != nil {
			return err
		}
		log.Printf("ended %s, no container refers to it", mirror.local)
	}
	return nil
}

func report(ctx context.Context, mirror session, err error) {
	message := ""
	if err != nil {
		if errors.Is(ctx.Err(), context.Canceled) {
			return
		}
		message = err.Error()
	}
	holdLock.Lock()
	defer holdLock.Unlock()
	held := holdOf(mirror.name)
	if message != "" && message != held.logged {
		log.Printf("kept %s as it is: %s", mirror.local, message)
	}
	held.logged = message
}

func flushAll(ctx context.Context, name string) error {
	if err := runFor(ctx, "mutagen", "sync", "flush", name); err != nil {
		return err
	}
	sessions, err := listSessions()
	if err != nil {
		return err
	}
	for _, mirror := range sessions {
		if mirror.name == name && mirror.problem != "" {
			return errors.New(mirror.problem)
		}
	}
	return nil
}

func dropMirror(mirror session) {
	if err := run("mutagen", "sync", "terminate", mirror.name); err != nil {
		log.Print(err)
		return
	}
	if isCopy(mirror.remote) && filepath.Clean(mirror.remote) == mirror.remote {
		if err := run("ssh", remoteHost, "rm -rf "+quoted(mirror.remote)); err != nil {
			log.Print(err)
		}
	}
}

func isCopy(remote string) bool {
	return strings.HasPrefix(remote, mirrorPrefix+"/")
}

func waitForFileSync() {
	for deadline := time.Now().Add(10 * time.Second); time.Now().Before(deadline); time.Sleep(200 * time.Millisecond) {
		if exec.Command("mutagen", "sync", "list").Run() == nil {
			return
		}
	}
}

func createMirrors(roots map[string]string) (func(), error) {
	if len(roots) == 0 {
		return func() {}, nil
	}
	waitForFileSync()
	var names []string
	for local := range roots {
		names = append(names, sessionName(local))
	}
	release := claim(names)
	err := inParallel(names, func(name string) error {
		for local, remote := range roots {
			if sessionName(local) == name {
				return createMirror(name, local, remote)
			}
		}
		return nil
	})
	if err != nil {
		release()
		return nil, err
	}
	return release, nil
}

func resumeMirrors(id string) (func(), error) {
	var used struct {
		Mounts []struct{ Type, Source string }
	}
	if getJSON("/containers/"+id+"/json", &used) != nil {
		return func() {}, nil
	}
	waitForFileSync()
	sessions, err := listSessions()
	if err != nil {
		return nil, err
	}
	needed := needs([]container{{State: "running", Mounts: used.Mounts}}, sessions)
	var names []string
	for name := range needed {
		names = append(names, name)
	}
	release := claim(names)
	if err := inParallel(names, useMirror); err != nil {
		release()
		return nil, err
	}
	return release, nil
}

func inParallel(names []string, work func(string) error) error {
	failures := make([]error, len(names))
	var group sync.WaitGroup
	for index, name := range names {
		group.Go(func() { failures[index] = work(name) })
	}
	group.Wait()
	return errors.Join(failures...)
}

func working(name string) func() {
	holdLock.Lock()
	held := holdOf(name)
	holdLock.Unlock()
	held.work.Lock()
	return held.work.Unlock
}

func createMirror(name, local, remote string) error {
	defer working(name)()
	if exec.Command("mutagen", "sync", "list", name).Run() != nil {
		parent := remote
		if info, err := os.Stat(local); err != nil || !info.IsDir() {
			parent = filepath.Dir(remote)
		}
		if err := run("ssh", remoteHost, "mkdir -p "+quoted(parent)); err != nil {
			return err
		}
		if err := run("mutagen", "sync", "create", "--name", name, "--label", sessionLabel,
			"--sync-mode", "two-way-resolved", "--default-file-mode", "0644", "--default-directory-mode", "0755",
			local, remoteHost+":"+remote); err != nil {
			return err
		}
	}
	if err := resumeIfPaused(name); err != nil {
		return err
	}
	return run("mutagen", "sync", "flush", name)
}

func useMirror(name string) error {
	defer working(name)()
	if err := resumeIfPaused(name); err != nil {
		return err
	}
	if err := run("mutagen", "sync", "flush", name); err != nil {
		log.Print(err)
	}
	return nil
}

func resumeIfPaused(name string) error {
	sessions, err := listSessions()
	if err != nil {
		return err
	}
	for _, mirror := range sessions {
		if mirror.name == name && mirror.paused {
			return run("mutagen", "sync", "resume", name)
		}
	}
	return nil
}

func quoted(path string) string {
	return "'" + strings.ReplaceAll(path, "'", `'\''`) + "'"
}

func run(name string, args ...string) error {
	return runFor(context.Background(), name, args...)
}

func runFor(ctx context.Context, name string, args ...string) error {
	output, err := exec.CommandContext(ctx, name, args...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("%s %s: %v: %s", name, strings.Join(args, " "), err, strings.TrimSpace(string(output)))
	}
	return nil
}
