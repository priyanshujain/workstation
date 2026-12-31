package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"time"
)

const (
	remoteSocket = "/var/run/docker.sock"
	hostName     = "host.docker.internal"
	healthPath   = "/workstation/health"

	probeEvery         = 3 * time.Second
	longestProbe       = 10 * time.Second
	longestProbeOnWake = 5 * time.Second
	longestSilence     = 30 * time.Second
	longestStall       = time.Minute
	longestControl     = 10 * time.Second
	longestAddress     = 5 * time.Second
)

var (
	remoteHost   string
	home         string
	mirrorPrefix string
	listenPath   string
	upstreamPath string
	controlPath  string

	createPath = regexp.MustCompile(`^(/v[0-9.]+)?/containers/create$`)
	usePath    = regexp.MustCompile(`^(/v[0-9.]+)?/containers/([^/]+)/(start|restart|exec)$`)
	streamPath = regexp.MustCompile(`^(/v[0-9.]+)?/(containers/[^/]+/attach|exec/[^/]+/start)$`)

	upstream = &http.Client{Transport: &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return (&net.Dialer{}).DialContext(ctx, "unix", upstreamPath)
		},
	}}
)

func main() {
	var err error
	home, err = os.UserHomeDir()
	if err != nil {
		log.Fatal(err)
	}
	flag.StringVar(&remoteHost, "host", "", "ssh host that runs the docker engine")
	dir := flag.String("dir", filepath.Join(home, ".docker", "run"), "directory for the sockets")
	flag.Parse()
	if remoteHost == "" {
		log.Fatal("-host is required")
	}
	mirrorPrefix = filepath.Join(home, ".docker-mirror")
	listenPath = filepath.Join(*dir, "docker.sock")
	upstreamPath = filepath.Join(*dir, remoteHost+".sock")
	controlPath = filepath.Join(*dir, remoteHost+".ctl")
	if err := os.MkdirAll(*dir, 0o700); err != nil {
		log.Fatal(err)
	}
	os.Remove(listenPath)
	listener, err := net.Listen("unix", listenPath)
	if err != nil {
		log.Fatal(err)
	}
	if err := os.Chmod(listenPath, 0o600); err != nil {
		log.Fatal(err)
	}
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	go func() {
		<-signals
		stopTunnel()
		os.Remove(listenPath)
		os.Exit(0)
	}()
	os.Setenv("MUTAGEN_DISABLE_AUTOSTART", "1")
	go superviseFileSync()
	go superviseTunnel()
	go superviseMirrors()
	log.Fatal(http.Serve(listener, http.HandlerFunc(serve)))
}

var (
	tunnelLock    sync.Mutex
	currentTunnel *exec.Cmd
)

func stopTunnel() {
	tunnelLock.Lock()
	defer tunnelLock.Unlock()
	if currentTunnel != nil && currentTunnel.Process != nil {
		currentTunnel.Process.Kill()
	}
}

func superviseFileSync() {
	for {
		exec.Command("mutagen", "daemon", "stop").Run()
		daemon := exec.Command("mutagen", "daemon", "run")
		daemon.Stderr = os.Stderr
		log.Print("file sync ended: ", daemon.Run())
		time.Sleep(time.Second)
	}
}

func superviseTunnel() {
	exec.Command("pkill", "-KILL", "-f", "ssh -M -S "+controlPath+" ").Run()
	for {
		os.Remove(upstreamPath)
		os.Remove(controlPath)
		forgetPorts()
		ctx, cancel := context.WithCancel(context.Background())
		tunnel := exec.CommandContext(ctx, "ssh", "-M", "-S", controlPath, "-N", "-T",
			"-o", "ControlPersist=no", "-o", "BatchMode=yes",
			"-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2",
			"-o", "ExitOnForwardFailure=yes", "-o", "StreamLocalBindUnlink=yes",
			"-L", upstreamPath+":"+remoteSocket, remoteHost)
		tunnel.Stderr = os.Stderr
		if err := tunnel.Start(); err != nil {
			cancel()
			engine.failed(unreachable)
			log.Print("ssh: ", err)
			time.Sleep(time.Second)
			continue
		}
		tunnelLock.Lock()
		currentTunnel = tunnel
		tunnelLock.Unlock()
		go watchContainers(ctx)
		go watchTunnel(ctx, cancel)
		log.Print("ssh tunnel ended: ", tunnel.Wait())
		cancel()
		engine.failed(unreachable)
		time.Sleep(time.Second)
	}
}

type problem string

const (
	unreachable problem = "unreachable"
	unanswered  problem = "unanswered"
	engineDown  problem = "engineDown"
)

type health struct {
	lock     sync.Mutex
	answered time.Time
	checked  time.Time
	problem  problem
}

var engine = health{answered: time.Now(), checked: time.Now(), problem: unreachable}

func (health *health) succeeded() {
	health.lock.Lock()
	defer health.lock.Unlock()
	health.answered = time.Now()
	health.checked = health.answered
	health.problem = ""
}

func (health *health) failed(problem problem) {
	health.lock.Lock()
	defer health.lock.Unlock()
	health.problem = problem
	health.checked = time.Now()
}

func (health *health) report(w http.ResponseWriter) {
	health.lock.Lock()
	defer health.lock.Unlock()
	if time.Since(health.checked) > longestStall {
		http.Error(w, "the check of the engine is stuck", http.StatusServiceUnavailable)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(map[string]any{
		"host":          remoteHost,
		"silentSeconds": int(time.Since(health.answered).Seconds()),
		"problem":       health.problem,
	})
}

func watchTunnel(ctx context.Context, restart context.CancelFunc) {
	answered := time.Now()
	for {
		limit := longestProbe
		if silentFor(answered) > longestSilence {
			limit = longestProbeOnWake
		}
		err := pingEngine(ctx, limit)
		if ctx.Err() != nil {
			return
		}
		if err == nil {
			answered = time.Now()
			engine.succeeded()
		} else {
			engine.failed(problemOf(err))
			if silentFor(answered) > longestSilence {
				log.Printf("docker on %s does not answer, starting the ssh tunnel again: %v", remoteHost, err)
				restart()
				return
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(probeEvery):
		}
	}
}

// The monotonic clock stops while the Mac sleeps, the wall clock can be set back.
func silentFor(since time.Time) time.Duration {
	return max(time.Since(since), time.Now().Round(0).Sub(since.Round(0)))
}

func pingEngine(ctx context.Context, limit time.Duration) error {
	ctx, cancel := context.WithTimeout(ctx, limit)
	defer cancel()
	request, _ := http.NewRequestWithContext(ctx, http.MethodGet, "http://docker/_ping", nil)
	response, err := upstream.Do(request)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	_, err = io.Copy(io.Discard, response.Body)
	return err
}

func problemOf(err error) problem {
	var failed *net.OpError
	switch {
	case errors.As(err, &failed) && failed.Op == "dial":
		return unreachable
	case errors.Is(err, context.DeadlineExceeded):
		return unanswered
	}
	return engineDown
}

func watchContainers(ctx context.Context) {
	if err := runOnHost(ctx, longestSilence, closeHome()); err != nil && ctx.Err() == nil {
		log.Printf("%s on %s may be open to other accounts: %v", home, remoteHost, err)
	}
	for ctx.Err() == nil {
		syncPorts()
		request, _ := http.NewRequestWithContext(ctx, http.MethodGet,
			`http://docker/events?filters={"type":["container"],"event":["start","die","destroy"]}`, nil)
		response, err := upstream.Do(request)
		if err == nil {
			wakeSettler()
			events := json.NewDecoder(response.Body)
			for {
				var event json.RawMessage
				if events.Decode(&event) != nil {
					break
				}
				syncPorts()
				wakeSettler()
			}
			response.Body.Close()
		}
		select {
		case <-ctx.Done():
		case <-time.After(time.Second):
		}
	}
}

var (
	portLock  sync.Mutex
	forwarded = map[int]bool{}
)

func forgetPorts() {
	portLock.Lock()
	forwarded = map[int]bool{}
	portLock.Unlock()
}

func syncPorts() {
	portLock.Lock()
	defer portLock.Unlock()
	var containers []struct {
		Ports []struct {
			PublicPort int
			Type       string
		}
	}
	if err := getJSON("/containers/json", &containers); err != nil {
		return
	}
	wanted := map[int]bool{}
	for _, container := range containers {
		for _, port := range container.Ports {
			if port.PublicPort > 0 && port.Type == "tcp" {
				wanted[port.PublicPort] = true
			}
		}
	}
	for port := range forwarded {
		if !wanted[port] {
			controlTunnel("cancel", port)
			delete(forwarded, port)
		}
	}
	for port := range wanted {
		if !forwarded[port] {
			if err := controlTunnel("forward", port); err != nil {
				log.Printf("forward port %d: %v", port, err)
				continue
			}
			forwarded[port] = true
		}
	}
}

func controlTunnel(action string, port int) error {
	ctx, cancel := context.WithTimeout(context.Background(), longestControl)
	defer cancel()
	output, err := exec.CommandContext(ctx, "ssh", "-F", "none", "-S", controlPath, "-O", action,
		"-L", fmt.Sprintf("%d:127.0.0.1:%d", port, port), remoteHost).CombinedOutput()
	if err != nil {
		if strings.Contains(string(output), "Control socket") {
			stopTunnel()
		}
		return fmt.Errorf("%v: %s", err, strings.TrimSpace(string(output)))
	}
	return nil
}

type statusError int

func (status statusError) Error() string {
	return "docker answered " + http.StatusText(int(status))
}

func getJSON(path string, value any) error {
	return getJSONFor(context.Background(), path, value)
}

func getJSONFor(ctx context.Context, path string, value any) error {
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	request, _ := http.NewRequestWithContext(ctx, http.MethodGet, "http://docker"+path, nil)
	response, err := upstream.Do(request)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		return statusError(response.StatusCode)
	}
	return json.NewDecoder(response.Body).Decode(value)
}

type duplex interface {
	io.ReadWriteCloser
	CloseWrite() error
}

func dialUpstream() (duplex, error) {
	deadline := time.Now().Add(20 * time.Second)
	for {
		conn, err := net.Dial("unix", upstreamPath)
		if err == nil {
			return conn.(*net.UnixConn), nil
		}
		if time.Now().After(deadline) {
			return nil, fmt.Errorf("no connection to docker on %s: %w", remoteHost, err)
		}
		time.Sleep(200 * time.Millisecond)
	}
}

func serve(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path == healthPath {
		engine.report(w)
		return
	}
	started := false
	if r.Method == http.MethodPost {
		if createPath.MatchString(r.URL.Path) {
			release, err := rewriteCreate(r)
			if err != nil {
				fail(w, http.StatusInternalServerError, err)
				return
			}
			defer release()
		} else if match := usePath.FindStringSubmatch(r.URL.Path); match != nil {
			started = match[3] != "exec"
			release, err := resumeMirrors(r.Context(), match[2])
			if err != nil {
				fail(w, http.StatusInternalServerError, err)
				return
			}
			defer release()
		}
	}
	up, err := dialUpstream()
	if err != nil {
		fail(w, http.StatusBadGateway, err)
		return
	}
	defer up.Close()
	stopWatch := context.AfterFunc(r.Context(), func() { up.Close() })
	defer stopWatch()
	if r.Host == "" {
		r.Host = "docker"
	}
	if err := r.Write(up); err != nil {
		fail(w, http.StatusBadGateway, err)
		return
	}
	reader := bufio.NewReader(up)
	response, err := http.ReadResponse(reader, r)
	if err != nil {
		fail(w, http.StatusBadGateway, err)
		return
	}
	defer response.Body.Close()
	rawStream := response.StatusCode == http.StatusOK && streamPath.MatchString(r.URL.Path) &&
		response.ContentLength < 0 && len(response.TransferEncoding) == 0
	if response.StatusCode == http.StatusSwitchingProtocols || rawStream {
		stopWatch()
		splice(w, response, reader, up)
		return
	}
	if started && response.StatusCode < 300 {
		syncPorts()
	}
	for name, values := range response.Header {
		w.Header()[name] = values
	}
	w.WriteHeader(response.StatusCode)
	flusher, _ := w.(http.Flusher)
	if flusher != nil {
		flusher.Flush()
	}
	buffer := make([]byte, 32*1024)
	for {
		n, err := response.Body.Read(buffer)
		if n > 0 {
			if _, writeErr := w.Write(buffer[:n]); writeErr != nil {
				return
			}
			if flusher != nil {
				flusher.Flush()
			}
		}
		if err != nil {
			return
		}
	}
}

func splice(w http.ResponseWriter, response *http.Response, reader *bufio.Reader, up duplex) {
	hijacker, ok := w.(http.Hijacker)
	if !ok {
		fail(w, http.StatusInternalServerError, errors.New("connection cannot be hijacked"))
		return
	}
	client, buffered, err := hijacker.Hijack()
	if err != nil {
		return
	}
	defer client.Close()
	fmt.Fprintf(client, "HTTP/1.1 %s\r\n", response.Status)
	response.Header.Write(client)
	io.WriteString(client, "\r\n")
	go func() {
		io.Copy(up, buffered.Reader)
		up.CloseWrite()
	}()
	io.Copy(client, reader)
}

func fail(w http.ResponseWriter, status int, err error) {
	log.Print(err)
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(map[string]string{"message": "remote docker: " + err.Error()})
}

type placement struct {
	source     string
	syncLocal  string
	syncRemote string
}

func place(source string) (placement, bool) {
	clean := filepath.Clean(source)
	if strings.HasPrefix(clean, mirrorPrefix+"/") {
		return placement{}, false
	}
	if strings.HasPrefix(clean, home+"/") {
		root := projectRoot(clean)
		return placement{clean, root, root}, true
	}
	if strings.HasPrefix(clean, "/tmp/") || strings.HasPrefix(clean, "/var/folders/") {
		clean = "/private" + clean
	}
	for _, prefix := range []string{"/private/tmp/", "/private/var/folders/", "/Volumes/"} {
		if strings.HasPrefix(clean, prefix) {
			return placement{mirrorPrefix + clean, clean, mirrorPrefix + clean}, true
		}
	}
	return placement{}, false
}

func projectRoot(path string) string {
	dir := path
	if info, err := os.Stat(path); err != nil || !info.IsDir() {
		dir = filepath.Dir(path)
	}
	for ; strings.HasPrefix(dir, home+"/"); dir = filepath.Dir(dir) {
		if _, err := os.Stat(filepath.Join(dir, ".git")); err == nil {
			return dir
		}
	}
	return path
}

func rewriteCreate(r *http.Request) (func(), error) {
	nothing := func() {}
	raw, err := io.ReadAll(r.Body)
	if err != nil {
		return nil, err
	}
	setBody := func(content []byte) {
		r.Body = io.NopCloser(bytes.NewReader(content))
		r.ContentLength = int64(len(content))
		r.TransferEncoding = nil
	}
	setBody(raw)
	var body map[string]any
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	if decoder.Decode(&body) != nil {
		return nothing, nil
	}
	hostConfig, _ := body["HostConfig"].(map[string]any)
	if hostConfig == nil {
		hostConfig = map[string]any{}
		body["HostConfig"] = hostConfig
	}
	roots := map[string]string{}
	binds, _ := hostConfig["Binds"].([]any)
	for i, bind := range binds {
		spec, _ := bind.(string)
		source, rest, found := strings.Cut(spec, ":")
		if !found || !strings.HasPrefix(source, "/") {
			continue
		}
		if isDockerSocket(source) {
			binds[i] = remoteSocket + ":" + rest
			continue
		}
		placed, ok := place(source)
		if !ok {
			continue
		}
		if !exists(source) {
			if err := os.MkdirAll(source, 0o755); err != nil {
				return nil, err
			}
		}
		roots[placed.syncLocal] = placed.syncRemote
		binds[i] = placed.source + ":" + rest
	}
	mounts, _ := hostConfig["Mounts"].([]any)
	for _, entry := range mounts {
		mount, _ := entry.(map[string]any)
		source, _ := mount["Source"].(string)
		if mount["Type"] != "bind" || !strings.HasPrefix(source, "/") {
			continue
		}
		if isDockerSocket(source) {
			mount["Source"] = remoteSocket
			continue
		}
		placed, ok := place(source)
		if !ok {
			continue
		}
		if !exists(source) {
			options, _ := mount["BindOptions"].(map[string]any)
			if options["CreateMountpoint"] != true {
				continue
			}
			if err := os.MkdirAll(source, 0o755); err != nil {
				return nil, err
			}
		}
		roots[placed.syncLocal] = placed.syncRemote
		mount["Source"] = placed.source
	}
	if address := macAddress(); address != "" {
		hosts := []any{}
		existing, _ := hostConfig["ExtraHosts"].([]any)
		for _, entry := range existing {
			text, _ := entry.(string)
			cut := strings.IndexAny(text, ":=")
			if cut < 0 {
				hosts = append(hosts, entry)
				continue
			}
			if text[:cut] == hostName {
				continue
			}
			if text[cut+1:] == "host-gateway" {
				text = text[:cut+1] + address
			}
			hosts = append(hosts, text)
		}
		hostConfig["ExtraHosts"] = append(hosts, hostName+":"+address)
	}
	release, err := createMirrors(r.Context(), roots)
	if err != nil {
		return nil, err
	}
	content, err := json.Marshal(body)
	if err != nil {
		release()
		return nil, err
	}
	setBody(content)
	return release, nil
}

func isDockerSocket(path string) bool {
	return filepath.Clean(path) == listenPath
}

func isSocket(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.Mode()&os.ModeSocket != 0
}

func exists(path string) bool {
	_, err := os.Lstat(path)
	return err == nil
}

var (
	addressLock  sync.Mutex
	address      string
	addressFresh time.Time
)

func macAddress() string {
	addressLock.Lock()
	defer addressLock.Unlock()
	if time.Since(addressFresh) < 30*time.Second {
		return address
	}
	ctx, cancel := context.WithTimeout(context.Background(), longestAddress)
	defer cancel()
	output, err := exec.CommandContext(ctx, "tailscale", "ip", "-4").Output()
	if err != nil {
		log.Print("tailscale ip: ", err)
		return ""
	}
	address = strings.TrimSpace(string(output))
	addressFresh = time.Now()
	return address
}
