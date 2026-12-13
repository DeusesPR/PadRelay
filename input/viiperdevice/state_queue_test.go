package viiperdevice

import "testing"

type testState byte

func (s testState) MarshalBinary() ([]byte, error) { return []byte{byte(s)}, nil }

func TestQueueStateSendKeepsLatestGamepadReport(t *testing.T) {
	d := Device{stateChan: make(chan []byte, gamepadQueueSize), coalesce: true, done: make(chan struct{})}
	d.state = testState(1)
	d.QueueStateSend()
	d.state = testState(2)
	d.QueueStateSend()
	if report := <-d.stateChan; len(report) != 1 || report[0] != 2 {
		t.Fatalf("queued report = %v, want [2]", report)
	}
}

func TestQueueStateSendPreservesInputEventOrder(t *testing.T) {
	d := Device{stateChan: make(chan []byte, stateBufferSize), done: make(chan struct{})}
	for i := range stateBufferSize + 1 {
		d.state = testState(i)
		d.QueueStateSend()
	}
	for i := range stateBufferSize {
		if report := <-d.stateChan; len(report) != 1 || report[0] != byte(i) {
			t.Fatalf("queued report = %v, want [%d]", report, i)
		}
	}
}
