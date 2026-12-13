package input

import "errors"

var ErrEmptyDevice = errors.New("device has no gamepads")
var ErrNoDeviceForID = errors.New("no device found for given id")
