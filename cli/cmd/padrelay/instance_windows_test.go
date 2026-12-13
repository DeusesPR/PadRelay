package padrelay

import (
	"context"
	"fmt"
	"os"
	"sync"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

// These tests use real session-local kernel objects, always with private
// test names. Foreground grants and editor activation are fakes.
func testInstanceName() string {
	return fmt.Sprintf("Local\\PadRelay.Test.%d.%d", os.Getpid(), time.Now().UnixNano())
}

func TestExplicitLaunchQueuesOneActivation(t *testing.T) {
	testExplicitLaunches(t, 1)
}

func TestConcurrentLaunchesHaveOneOwner(t *testing.T) {
	testExplicitLaunches(t, 8)
}

func TestSetupQuitUsesTrayWithoutOpeningEditor(t *testing.T) {
	name := testInstanceName()
	owner, err := acquireInstance(name, false, nil)
	if err != nil || owner == nil {
		t.Fatalf("create test instance: %v", err)
	}
	defer owner.close()
	ptr, err := windows.UTF16PtrFromString(name + ".QuitForSetup")
	if err != nil {
		t.Fatal(err)
	}
	request, err := windows.OpenEvent(windows.EVENT_MODIFY_STATE, false, ptr)
	if err != nil {
		t.Fatal(err)
	}
	defer windows.CloseHandle(request)
	owner.listen(t.Context(), func() { t.Error("installer opened the editor") })
	// A cancelled request must leave the app able to receive the next one.
	for range 2 {
		if err := windows.SetEvent(request); err != nil {
			t.Fatal(err)
		}
		select {
		case <-owner.setupQuit:
		case <-time.After(3 * time.Second):
			t.Fatal("quit request did not reach the tray")
		}
	}
}

func testExplicitLaunches(t *testing.T, count int) {
	t.Helper()
	name := testInstanceName()
	start := make(chan struct{})
	owners := make(chan *appInstance, count)
	var group sync.WaitGroup
	for range count {
		group.Go(func() {
			<-start
			instance, err := acquireInstance(name, true, func() {})
			if err != nil {
				t.Error(err)
			} else if instance != nil {
				owners <- instance
			}
		})
	}
	close(start)
	group.Wait()
	close(owners)
	if len(owners) != 1 {
		t.Errorf("got %d owners", len(owners))
	}
	for owner := range owners {
		// A double-click before the tray is ready leaves just one request.
		for _, want := range []uint32{windows.WAIT_OBJECT_0, uint32(windows.WAIT_TIMEOUT)} {
			if got, err := windows.WaitForSingleObject(owner.activate, 0); err != nil || got != want {
				t.Errorf("pending activation: got %d err %v, want %d", got, err, want)
			}
		}
		owner.close()
	}
}

func TestHiddenInstanceActivation(t *testing.T) {
	name := testInstanceName()
	grants := 0
	launch := func(request bool) *appInstance {
		t.Helper()
		instance, err := acquireInstance(name, request, func() { grants++ })
		if err != nil {
			t.Fatal(err)
		}
		return instance
	}
	first := launch(false)
	if first == nil {
		t.Fatal("missing initial owner")
	}
	activations := make(chan struct{}, 4)
	func() {
		defer first.close()
		duplicate := func(request bool) {
			t.Helper()
			if other := launch(request); other != nil {
				other.close()
				t.Fatal("second launch would initialize a second controller session")
			}
		}
		duplicate(false)
		if got, err := windows.WaitForSingleObject(first.activate, 0); err != nil || got != uint32(windows.WAIT_TIMEOUT) {
			t.Fatalf("quiet launch signaled the editor: %d %v", got, err)
		}
		// A request during startup is delivered once the editor is ready.
		duplicate(true)
		ctx, cancel := context.WithCancel(t.Context())
		defer cancel()
		first.listen(ctx, func() { activations <- struct{}{} })
		for i := 1; i <= 2; i++ {
			if i == 2 {
				duplicate(true) // raise the same editor through its existing callback
			}
			select {
			case <-activations:
			case <-time.After(3 * time.Second):
				t.Fatalf("activation %d never arrived", i)
			}
			if grants != i {
				t.Fatalf("foreground grants %d, want %d", grants, i)
			}
		}
		cancel()
		duplicate(true)
	}()
	if len(activations) != 0 {
		t.Error("activated the editor during shutdown")
	}
	next := launch(false)
	if next == nil {
		t.Fatal("mutex leaked across restart")
	}
	defer next.close()
	if got, err := windows.WaitForSingleObject(next.activate, 0); err != nil || got != uint32(windows.WAIT_TIMEOUT) {
		t.Fatalf("restart inherited a stale activation: %d %v", got, err)
	}
}
