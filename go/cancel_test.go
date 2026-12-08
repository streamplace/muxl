package muxl_test

import (
	"bytes"
	"context"
	"errors"
	"io"
	"testing"
	"time"

	muxl "github.com/streamplace/muxl/go"
)

// requireCancelled waits for a cancelled call to return context.Canceled.
func requireCancelled(t *testing.T, errCh <-chan error) {
	t.Helper()
	select {
	case err := <-errCh:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("want context.Canceled, got %v", err)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("call did not return after its context was cancelled")
	}
}

// A caller that cancels and stops reading events must get the call back,
// though the wasm still has output to write.
func TestCancelWithEventsUnread(t *testing.T) {
	eng := newEngine(t)
	frag := readFile(t, fixtureFmp4)
	ctx, cancel := context.WithCancel(context.Background())
	events := make(chan *muxl.Event)
	errCh := make(chan error, 1)
	go func() {
		errCh <- eng.SegmentEvents(ctx, bytes.NewReader(frag), events)
	}()
	select {
	case <-events:
	case err := <-errCh:
		t.Fatalf("returned before its first event: %v", err)
	case <-time.After(10 * time.Second):
		t.Fatal("no event arrived")
	}
	cancel()
	requireCancelled(t, errCh)
}

// Cancelling must also free a call waiting on input that never arrives.
func TestCancelWithInputStalled(t *testing.T) {
	eng := newEngine(t)
	prefix := readFile(t, fixtureFmp4)[:1024]
	ctx, cancel := context.WithCancel(context.Background())
	pr, pw := io.Pipe()
	t.Cleanup(func() { pw.Close() })
	errCh := make(chan error, 1)
	go func() {
		errCh <- eng.SegmentEvents(ctx, pr, make(chan *muxl.Event))
	}()
	// The prefix is taken off the pipe, then the wasm waits for the rest.
	wrote := make(chan error, 1)
	go func() {
		_, err := pw.Write(prefix)
		wrote <- err
	}()
	select {
	case err := <-wrote:
		if err != nil {
			t.Fatal(err)
		}
	case err := <-errCh:
		t.Fatalf("returned before reading its input: %v", err)
	case <-time.After(10 * time.Second):
		t.Fatal("input was never read")
	}
	cancel()
	requireCancelled(t, errCh)
}
