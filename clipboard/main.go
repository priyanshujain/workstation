package main

import (
	"bufio"
	"crypto/sha256"
	"fmt"
	"io"
	"log"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"time"
)

const (
	maxSize  = 64 << 20
	mimeNone = "none"
	mimeAck  = "ack"
)

type item struct {
	mime string
	data []byte
}

type clipboard interface {
	watch(changed chan<- struct{}) error
	read() (*item, error)
	write(it *item) error
}

func main() {
	log.SetFlags(log.LstdFlags)
	if len(os.Args) < 2 {
		usage()
	}
	switch os.Args[1] {
	case "serve":
		if err := newSyncer(newClipboard()).serve(os.Stdin, os.Stdout); err != nil && err != io.EOF {
			log.Fatal(err)
		}
	case "connect":
		if len(os.Args) != 3 {
			usage()
		}
		connect(os.Args[2])
	default:
		usage()
	}
}

func usage() {
	fmt.Fprintln(os.Stderr, "usage: clipsync serve | clipsync connect HOST")
	os.Exit(2)
}

func connect(host string) {
	s := newSyncer(newClipboard())
	for {
		cmd := exec.Command("ssh", "-T", "-o", "BatchMode=yes", "-o", "ControlMaster=no", "-o", "ControlPath=none",
			"-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2", host, "clipsync", "serve")
		cmd.Stderr = os.Stderr
		in, _ := cmd.StdinPipe()
		out, _ := cmd.StdoutPipe()
		if err := cmd.Start(); err != nil {
			log.Print(err)
		} else {
			log.Printf("disconnected: %v", s.connect(out, in))
			in.Close()
			cmd.Process.Kill()
			cmd.Wait()
		}
		time.Sleep(time.Second)
	}
}

type hash = [sha256.Size]byte

type syncer struct {
	cb        clipboard
	changed   chan struct{}
	watchErr  chan error
	confirmed hash
}

func newSyncer(cb clipboard) *syncer {
	s := &syncer{cb: cb, changed: make(chan struct{}, 1), watchErr: make(chan error, 1)}
	go func() { s.watchErr <- cb.watch(s.changed) }()
	return s
}

func (s *syncer) serve(r io.Reader, w io.Writer) error {
	current := s.current()
	if current == nil {
		current = &item{mime: mimeNone}
	}
	if err := writeItem(w, current); err != nil {
		return err
	}
	items, errs, stop := receive(r)
	defer stop()
	return s.exchange(items, errs, w, sha256.Sum256(current.data), true)
}

func (s *syncer) connect(r io.Reader, w io.Writer) error {
	items, errs, stop := receive(r)
	defer stop()
	select {
	case err := <-errs:
		return err
	case remote := <-items:
		log.Print("connected")
		last, err := s.reconcile(remote, w)
		if err != nil {
			return err
		}
		return s.exchange(items, errs, w, last, false)
	}
}

func (s *syncer) reconcile(remote *item, w io.Writer) (hash, error) {
	remoteHash := sha256.Sum256(remote.data)
	if local := s.current(); local != nil {
		localHash := sha256.Sum256(local.data)
		if localHash != remoteHash && localHash != s.confirmed {
			return localHash, writeItem(w, local)
		}
	}
	if remote.mime != mimeNone && remoteHash != s.confirmed {
		s.apply(remote)
		s.confirmed = remoteHash
	}
	return s.confirmed, nil
}

func (s *syncer) exchange(items <-chan *item, errs <-chan error, w io.Writer, last hash, acknowledge bool) error {
	for {
		select {
		case err := <-errs:
			return err
		case err := <-s.watchErr:
			return err
		case it := <-items:
			if it.mime == mimeAck {
				copy(s.confirmed[:], it.data)
				continue
			}
			last = sha256.Sum256(it.data)
			s.confirmed = last
			s.apply(it)
			if acknowledge {
				if err := writeItem(w, &item{mimeAck, last[:]}); err != nil {
					return err
				}
			}
		case <-s.changed:
			it := s.current()
			if it == nil {
				continue
			}
			h := sha256.Sum256(it.data)
			if h == last {
				continue
			}
			last = h
			if err := writeItem(w, it); err != nil {
				return err
			}
		}
	}
}

func (s *syncer) current() *item {
	it, err := s.cb.read()
	if err != nil {
		log.Printf("read clipboard: %v", err)
		return nil
	}
	if it == nil || len(it.data) == 0 || len(it.data) > maxSize {
		return nil
	}
	return it
}

func (s *syncer) apply(it *item) {
	if err := s.cb.write(it); err != nil {
		log.Printf("write clipboard: %v", err)
	}
}

func receive(r io.Reader) (<-chan *item, <-chan error, func()) {
	items := make(chan *item)
	errs := make(chan error, 1)
	done := make(chan struct{})
	go func() {
		br := bufio.NewReader(r)
		for {
			it, err := readItem(br)
			if err != nil {
				errs <- err
				return
			}
			select {
			case items <- it:
			case <-done:
				return
			}
		}
	}()
	return items, errs, func() { close(done) }
}

func writeItem(w io.Writer, it *item) error {
	if _, err := fmt.Fprintf(w, "%s %d\n", it.mime, len(it.data)); err != nil {
		return err
	}
	_, err := w.Write(it.data)
	return err
}

func readItem(br *bufio.Reader) (*item, error) {
	header, err := br.ReadString('\n')
	if err != nil {
		return nil, err
	}
	mime, size, ok := strings.Cut(strings.TrimSuffix(header, "\n"), " ")
	n, err := strconv.Atoi(size)
	if !ok || err != nil || n < 0 || n > maxSize {
		return nil, fmt.Errorf("bad header %q", header)
	}
	data := make([]byte, n)
	if _, err := io.ReadFull(br, data); err != nil {
		return nil, err
	}
	return &item{mime, data}, nil
}
