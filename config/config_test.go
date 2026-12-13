package config

import (
	"reflect"
	"strings"
	"testing"
)

// Every environment variable PadRelay reads must use the PADRELAY_ prefix.
func TestEnvPrefix(t *testing.T) {
	var check func(rt reflect.Type)
	count := 0
	check = func(rt reflect.Type) {
		for i := 0; i < rt.NumField(); i++ {
			f := rt.Field(i)
			if env := f.Tag.Get("env"); env != "" {
				count++
				if !strings.HasPrefix(env, "PADRELAY_") {
					t.Errorf("%s.%s: env %q lacks the PADRELAY_ prefix", rt.Name(), f.Name, env)
				}
			}
			if f.Type.Kind() == reflect.Struct {
				check(f.Type)
			}
		}
	}
	for _, v := range []any{Global{}, Steam{}, RunMisc{}, Window{}, ControllerEmulation{}, Viiper{}, KbMEmuation{}} {
		check(reflect.TypeOf(v))
	}
	if count == 0 {
		t.Fatal("no env tags found")
	}
}
