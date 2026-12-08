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
	ctx, cancel := context.WithCancel(context.Background())
	events := make(chan *muxl.Event)
	errCh := make(chan error, 1)
	go func() {
		errCh <- eng.SegmentEvents(ctx, bytes.NewReader(readFile(t, fixtureFmp4)), events)
	}()
	<-events
	cancel()
	requireCancelled(t, errCh)
}

// Cancelling must also free a call waiting on input that never arrives.
func TestCancelWithInputStalled(t *testing.T) {
	eng := newEngine(t)
	ctx, cancel := context.WithCancel(context.Background())
	pr, pw := io.Pipe()
	t.Cleanup(func() { pw.Close() })
	errCh := make(chan error, 1)
	go func() {
		errCh <- eng.SegmentEvents(ctx, pr, make(chan *muxl.Event))
	}()
	// The prefix is taken off the pipe, then the wasm waits for the rest.
	if _, err := pw.Write(readFile(t, fixtureFmp4)[:1024]); err != nil {
		t.Fatal(err)
	}
	cancel()
	requireCancelled(t, errCh)
}
