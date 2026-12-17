package main

import (
	"bufio"
	"bytes"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
)

type wayland struct{}

func newClipboard() clipboard {
	if os.Getenv("XDG_RUNTIME_DIR") == "" {
		os.Setenv("XDG_RUNTIME_DIR", fmt.Sprintf("/run/user/%d", os.Getuid()))
	}
	if os.Getenv("WAYLAND_DISPLAY") == "" {
		sockets, _ := filepath.Glob(filepath.Join(os.Getenv("XDG_RUNTIME_DIR"), "wayland-[0-9]"))
		if len(sockets) > 0 {
			os.Setenv("WAYLAND_DISPLAY", filepath.Base(sockets[0]))
		}
	}
	return wayland{}
}

func (wayland) watch(changed chan<- struct{}) error {
	cmd := exec.Command("wl-paste", "--watch", "echo")
	cmd.SysProcAttr = &syscall.SysProcAttr{Pdeathsig: syscall.SIGTERM}
	out, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	if err := cmd.Start(); err != nil {
		return err
	}
	sc := bufio.NewScanner(out)
	for sc.Scan() {
		select {
		case changed <- struct{}{}:
		default:
		}
	}
	return fmt.Errorf("wl-paste --watch exited: %v", cmd.Wait())
}

func (wayland) read() (*item, error) {
	out, err := exec.Command("wl-paste", "--list-types").Output()
	if err != nil {
		return nil, nil
	}
	types := strings.Fields(string(out))
	has := func(t string) bool {
		for _, x := range types {
			if x == t {
				return true
			}
		}
		return false
	}
	if has("x-kde-passwordManagerHint") {
		return nil, nil
	}
	if has("image/png") {
		data, err := exec.Command("wl-paste", "-t", "image/png").Output()
		return &item{"image/png", data}, err
	}
	for _, t := range []string{"text/plain;charset=utf-8", "UTF8_STRING", "text/plain"} {
		if has(t) {
			data, err := exec.Command("wl-paste", "-n", "-t", t).Output()
			return &item{"text/plain", data}, err
		}
	}
	return nil, nil
}

func (wayland) write(it *item) error {
	cmd := exec.Command("wl-copy", "-t", "text/plain")
	if it.mime == "image/png" {
		cmd = exec.Command("wl-copy", "-t", "image/png")
	}
	cmd.Stdin = bytes.NewReader(it.data)
	return cmd.Run()
}
