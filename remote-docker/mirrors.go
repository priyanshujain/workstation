package main

import (
	"context"
	"crypto/sha1"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	settleEvery     = 10 * time.Minute
	goneFor         = 10 * time.Minute
	tunnelWait      = 30 * time.Second
	eventsGather    = 500 * time.Millisecond
	retryAfter      = 2 * time.Minute
	longestFlush    = 10 * time.Minute
	longestCreate   = time.Hour
	longestCommand  = time.Minute
	namedFiles      = 5
	sessionLabel    = "docker-project=true"
	sessionTemplate = `{{json .}}`
)

type session struct {
	name, local, remote string
	paused              bool
	problem             string
	unread              string
}

type mount struct{ Type, Source string }

type container struct {
	State  string
	Mounts []mount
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
	ctx, cancel := context.WithTimeout(context.Background(), longestCommand)
	defer cancel()
	output, err := exec.CommandContext(ctx, "mutagen", "sync", "list", "--label-selector", sessionLabel,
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
		ScanProblems       []struct{ Path string }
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
		var unread []string
		for _, file := range entry.Alpha.ScanProblems {
			unread = append(unread, "Mac:"+file.Path)
		}
		for _, file := range entry.Beta.ScanProblems {
			unread = append(unread, remoteHost+":"+file.Path)
		}
		found = append(found, session{
			name: entry.Name, local: entry.Alpha.Path, remote: entry.Beta.Path,
			paused: entry.Paused, problem: problem, unread: summary(unread),
		})
	}
	return found, nil
}

func summary(files []string) string {
	if len(files) == 0 {
		return ""
	}
	return fmt.Sprintf("%d files: %s", len(files), strings.Join(files[:min(len(files), namedFiles)], ", "))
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
	work         chan struct{}
	claims       int
	version      int
	interrupt    context.CancelFunc
	missingSince time.Time
	logged       string
	loggedUnread string
}

var (
	holdLock sync.Mutex
	holds    = map[string]*hold{}
	wake     = make(chan struct{}, 1)
)

func holdOf(name string) *hold {
	if holds[name] == nil {
		holds[name] = &hold{work: make(chan struct{}, 1)}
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
	select {
	case held.work <- struct{}{}:
	default:
		return nil, nil, false
	}
	holdLock.Lock()
	defer holdLock.Unlock()
	if held.claims > 0 || held.version != version {
		<-held.work
		return nil, nil, false
	}
	ctx, cancel := context.WithTimeout(context.Background(), longestFlush)
	held.interrupt = cancel
	return ctx, func() {
		holdLock.Lock()
		held.interrupt = nil
		holdLock.Unlock()
		cancel()
		<-held.work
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
	seen := versions()
	sessions, err := listSessions()
	if err != nil {
		log.Print(err)
		return settleEvery
	}
	logUnread(sessions)
	var containers []container
	if err := getJSON("/containers/json?all=1", &containers); err != nil {
		return settleEvery
	}
	needed := needs(containers, sessions)
	var group sync.WaitGroup
	var failed atomic.Bool
	for _, mirror := range sessions {
		ctx, done, ok := settling(mirror.name, seen[mirror.name])
		if !ok {
			continue
		}
		group.Go(func() {
			defer done()
			if missing(mirror, needed[mirror.name]) {
				if goneLongEnough(mirror.name) {
					dropMirror(ctx, mirror)
				}
				return
			}
			err := settle(ctx, mirror, needed[mirror.name])
			report(ctx, mirror, err)
			if err != nil {
				failed.Store(true)
			}
		})
	}
	group.Wait()
	if failed.Load() {
		return retryAfter
	}
	return settleEvery
}

func missing(mirror session, wanted need) bool {
	gone := !exists(mirror.local) || isSocket(mirror.local)
	if !gone || wanted == running || wanted == created {
		holdLock.Lock()
		holdOf(mirror.name).missingSince = time.Time{}
		holdLock.Unlock()
	}
	return gone
}

func goneLongEnough(name string) bool {
	holdLock.Lock()
	defer holdLock.Unlock()
	held := holdOf(name)
	if held.missingSince.IsZero() {
		held.missingSince = time.Now()
	}
	return time.Since(held.missingSince) >= goneFor
}

func settle(ctx context.Context, mirror session, wanted need) error {
	switch wanted {
	case created:
		return nil
	case running:
		if mirror.paused {
			return runFor(ctx, "mutagen", "sync", "resume", mirror.name)
		}
		return nil
	}
	if mirror.paused {
		return nil
	}
	if err := flushAll(ctx, mirror.name); err != nil {
		return err
	}
	if err := protectPrivate(ctx, mirror.local, mirror.remote); err != nil {
		return err
	}
	if err := runFor(ctx, "mutagen", "sync", "pause", mirror.name); err != nil {
		return err
	}
	log.Printf("paused %s, no running container uses it", mirror.local)
	return nil
}

func logUnread(sessions []session) {
	holdLock.Lock()
	defer holdLock.Unlock()
	for _, mirror := range sessions {
		held := holdOf(mirror.name)
		if mirror.paused || mirror.unread == held.loggedUnread {
			continue
		}
		if mirror.unread != "" {
			log.Printf("not synced in %s, cannot be read: %s", mirror.local, mirror.unread)
		}
		held.loggedUnread = mirror.unread
	}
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

func dropMirror(ctx context.Context, mirror session) {
	if err := runFor(ctx, "mutagen", "sync", "terminate", mirror.name); err != nil {
		log.Print(err)
		return
	}
	log.Printf("ended %s, it is gone from the Mac", mirror.local)
	if isCopy(mirror.remote) && filepath.Clean(mirror.remote) == mirror.remote {
		if err := runFor(ctx, "ssh", remoteHost, "rm -rf "+quoted(mirror.remote)); err != nil {
			log.Print(err)
		}
	}
}

func isCopy(remote string) bool {
	return strings.HasPrefix(remote, mirrorPrefix+"/")
}

func waitForFileSync() {
	for deadline := time.Now().Add(10 * time.Second); time.Now().Before(deadline); time.Sleep(200 * time.Millisecond) {
		ctx, cancel := context.WithDeadline(context.Background(), deadline)
		err := exec.CommandContext(ctx, "mutagen", "sync", "list").Run()
		cancel()
		if err == nil {
			return
		}
	}
}

func createMirrors(ctx context.Context, roots map[string]string) (func(), error) {
	if len(roots) == 0 {
		return func() {}, nil
	}
	waitForFileSync()
	locals := map[string]string{}
	var names []string
	for local := range roots {
		name := sessionName(local)
		locals[name] = local
		names = append(names, name)
	}
	release := claim(names)
	ctx, cancel := context.WithTimeout(ctx, longestCreate)
	defer cancel()
	err := inParallel(names, func(name string) error {
		return createMirror(ctx, name, locals[name], roots[locals[name]])
	})
	if err != nil {
		release()
		return nil, err
	}
	return release, nil
}

func resumeMirrors(ctx context.Context, id string, starts bool) (func(), error) {
	mounted, err := boundFolders(ctx, id)
	if err != nil {
		return nil, err
	}
	if len(mounted.Mounts) == 0 {
		return func() {}, nil
	}
	waitForFileSync()
	sessions, err := listSessions()
	if err != nil {
		return nil, err
	}
	needed := needs([]container{mounted}, sessions)
	var names []string
	used := map[string]session{}
	for _, mirror := range sessions {
		if _, ok := needed[mirror.name]; ok {
			names = append(names, mirror.name)
			used[mirror.name] = mirror
		}
	}
	release := claim(names)
	ctx, cancel := context.WithTimeout(ctx, longestFlush)
	defer cancel()
	err = inParallel(names, func(name string) error { return useMirror(ctx, used[name], starts) })
	if err != nil {
		release()
		return nil, err
	}
	return release, nil
}

func boundFolders(ctx context.Context, id string) (container, error) {
	found := container{State: "running"}
	deadline := time.Now().Add(tunnelWait)
	for {
		err := getJSONFor(ctx, "/containers/"+id+"/json", &struct {
			Mounts *[]mount
		}{&found.Mounts})
		var status statusError
		if err == nil {
			found.Mounts = slices.DeleteFunc(found.Mounts, func(each mount) bool { return each.Type != "bind" })
			return found, nil
		}
		if errors.As(err, &status) {
			if status == http.StatusNotFound {
				return container{}, nil
			}
			return container{}, err
		}
		if ctx.Err() != nil || time.Now().After(deadline) {
			return container{}, fmt.Errorf("cannot ask docker on %s which folders the container uses: %w", remoteHost, err)
		}
		time.Sleep(200 * time.Millisecond)
	}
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

func working(ctx context.Context, name string) (func(), error) {
	holdLock.Lock()
	held := holdOf(name)
	holdLock.Unlock()
	select {
	case held.work <- struct{}{}:
		return func() { <-held.work }, nil
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

func createMirror(ctx context.Context, name, local, remote string) error {
	done, err := working(ctx, name)
	if err != nil {
		return err
	}
	defer done()
	sessions, err := listSessions()
	if err != nil {
		return err
	}
	if !slices.ContainsFunc(sessions, func(mirror session) bool { return mirror.name == name }) {
		parent := remote
		fileMode := "0644"
		if info, err := os.Stat(local); err != nil || !info.IsDir() {
			parent = filepath.Dir(remote)
			if err == nil && isPrivate(info) {
				fileMode = "0600"
			}
		}
		if err := runFor(ctx, "ssh", remoteHost, "mkdir -p "+quoted(parent)); err != nil {
			return err
		}
		if err := runFor(ctx, "mutagen", "sync", "create", "--name", name, "--label", sessionLabel,
			"--sync-mode", "two-way-resolved", "--default-file-mode", "0644", "--default-file-mode-beta", fileMode,
			"--default-directory-mode", "0755", local, remoteHost+":"+remote); err != nil {
			return err
		}
	}
	return refresh(ctx, name, local, remote, true)
}

func useMirror(ctx context.Context, mirror session, starts bool) error {
	done, err := working(ctx, mirror.name)
	if err != nil {
		return err
	}
	defer done()
	return refresh(ctx, mirror.name, mirror.local, mirror.remote, starts)
}

func refresh(ctx context.Context, name, local, remote string, starts bool) error {
	sessions, err := listSessions()
	if err != nil {
		return err
	}
	for _, mirror := range sessions {
		if mirror.name == name && mirror.paused {
			if err := runFor(ctx, "mutagen", "sync", "resume", name); err != nil {
				return err
			}
		}
	}
	if err := runFor(ctx, "mutagen", "sync", "flush", name); err != nil {
		return err
	}
	if starts {
		return protectPrivate(ctx, local, remote)
	}
	return nil
}

func isPrivate(info os.FileInfo) bool {
	return info.Mode().IsRegular() && info.Mode().Perm()&0o077 == 0
}

func privateFiles(local, remote string) []string {
	var found []string
	filepath.WalkDir(local, func(path string, entry os.DirEntry, err error) error {
		if err != nil || !entry.Type().IsRegular() {
			return nil
		}
		if info, err := entry.Info(); err == nil && isPrivate(info) {
			found = append(found, remote+strings.TrimPrefix(path, local))
		}
		return nil
	})
	return found
}

func protectPrivate(ctx context.Context, local, remote string) error {
	files := privateFiles(local, remote)
	if len(files) == 0 {
		return nil
	}
	protect := exec.CommandContext(ctx, "ssh", remoteHost, `xargs -0 sh -c 'for f; do [ ! -f "$f" ] || [ -L "$f" ] || chmod go-rwx "$f"; done' sh`)
	protect.Stdin = strings.NewReader(strings.Join(files, "\x00"))
	if output, err := protect.CombinedOutput(); err != nil {
		return fmt.Errorf("cannot make private files of %s private on %s: %v: %s", local, remoteHost, err, strings.TrimSpace(string(output)))
	}
	return nil
}

func quoted(path string) string {
	return "'" + strings.ReplaceAll(path, "'", `'\''`) + "'"
}

func runFor(ctx context.Context, name string, args ...string) error {
	output, err := exec.CommandContext(ctx, name, args...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("%s %s: %v: %s", name, strings.Join(args, " "), err, strings.TrimSpace(string(output)))
	}
	return nil
}
