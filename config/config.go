package config

// ControllerTypes lists the virtual controller types PadRelay can emulate.
var ControllerTypes = []string{"xbox360", "dualshock4", "dualsense", "dualsenseedge", "ns2pro"}

type Log struct {
	Level string `aliases:"l" help:"Log level: trace, debug, info, warn, error (default: info while setup is incomplete, warn otherwise)" env:"PADRELAY_LOG_LEVEL"`
	File  string `aliases:"lf" help:"Log file path" env:"PADRELAY_LOG_FILE"`
}

type Global struct {
	ConfigPath string `help:"Path to configuration file (json|yaml|toml)" name:"config" env:"PADRELAY_CONFIG"`
	Log        `embed:"" prefix:"log."`
	Marker     bool `help:"dummy, used for Steam Input layout" hidden:""`
	Diagnose   bool `help:"Write a diagnostic report (Steam, marker, CEF, USB/IP driver, VIIPER) to stdout and the data directory, then exit"`
}

type Steam struct {
	InstallDir         string `help:"Steam installation directory (optional, will attempt to auto-detect if not set)" env:"PADRELAY_STEAM_INSTALL_DIR"`
	UserID             uint32 `help:"Active Steam user ID (optional, will attempt to auto-detect if not set)" env:"PADRELAY_STEAM_USER_ID"`
	CEFRemoteDebugPort uint16 `help:"CEF remote debugging port (optional, will attempt to auto-detect if not set)" env:"PADRELAY_STEAM_CEF_REMOTE_DEBUG_PORT"`
	WaitForLogin       bool   `help:"Wait for Steam to log in before starting" default:"false"`
}

type RunMisc struct {
	NoSteam bool `default:"false" help:"Run in no-Steam mode" env:"PADRELAY_NO_STEAM"`
}

type Window struct {
	MaxFPS     uint32 `default:"60" help:"Maximum FPS for the Steam overlay window (does not affect inputs)" env:"PADRELAY_MAX_FPS"`
	IdleFPS    uint32 `default:"4" help:"FPS of the Steam overlay window while the overlay is known to be closed (0 = no presents); has no effect while the overlay state is unknown" env:"PADRELAY_IDLE_FPS"`
	Fullscreen bool   `default:"false" aliases:"f" help:"Show the transparent fullscreen window that hosts the Steam overlay" env:"PADRELAY_FULLSCREEN"`
}

type ControllerEmulation struct {
	DefaultControllerType string `default:"xbox360" aliases:"ct" enum:"xbox360,dualshock4,dualsense,dualsenseedge,ns2pro" help:"Default controller type for emulation" env:"PADRELAY_DEFAULT_CONTROLLER_TYPE"`

	GyroPassthrough       bool `default:"false" aliases:"gp" help:"Enable gyro passthrough for supported controllers" env:"PADRELAY_GYRO_PASSTHROUGH"`
	TouchpadPassthrough   bool `default:"false" aliases:"tp" help:"Enable touchpad passthrough for supported controllers" env:"PADRELAY_TOUCHPAD_PASSTHROUGH"`
	BackButtonPassthrough bool `default:"false" aliases:"bbp" help:"Enable back button passthrough for supported controllers (e.g. DualSense Edge)" env:"PADRELAY_BACK_BUTTON_PASSTHROUGH"`

	AllowSteamDesktopLayout bool `default:"false" help:"Allow/Use Steam's desktop configuration for emulated controllers" env:"PADRELAY_ALLOW_STEAM_DESKTOP_LAYOUT"`
	ImmediateSensorUpdates  bool `default:"true" help:"Immediately send sensor updates to VIIPER instead of waiting for the next input report; may reduce latency at the cost of increased CPU usage" env:"PADRELAY_IMMEDIATE_SENSOR_UPDATES"`
}

type Viiper struct {
	Address  string `default:"127.0.0.1:3242" aliases:"va" help:"VIIPER server address" env:"PADRELAY_VIIPER_ADDRESS"`
	Password string `aliases:"vp" help:"VIIPER server password" env:"PADRELAY_VIIPER_PASSWORD"`
	External bool   `help:"Use an existing VIIPER server at the configured address" env:"PADRELAY_VIIPER_EXTERNAL"`
}

type KbMEmuation struct {
	KeyboardMouseEmulation bool `default:"false" aliases:"kbm" help:"Forward Keyboard/Mouse when running over a network" env:"PADRELAY_KBM_EMULATION"`
}
