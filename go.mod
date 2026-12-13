module padrelay.local/padrelay

go 1.27.2

require (
	fyne.io/systray v1.12.2
	github.com/Alia5/VIIPER v0.9.0
	github.com/Alia5/VIIPER/padrelayembed v0.0.0
	github.com/alecthomas/kong v1.16.1
	github.com/alecthomas/kong-toml v0.4.1
	github.com/coder/websocket v1.8.15
	github.com/shirou/gopsutil/v4 v4.26.9
	golang.org/x/sys v0.49.0
	gopkg.in/yaml.v3 v3.0.1
)

require (
	github.com/ebitengine/purego v0.11.1 // indirect
	github.com/go-ole/go-ole v1.2.6 // indirect
	github.com/godbus/dbus/v5 v5.1.0 // indirect
	github.com/lufia/plan9stats v0.0.0-20211012122336-39d0f177ccd0 // indirect
	github.com/pelletier/go-toml v1.9.5 // indirect
	github.com/power-devops/perfstat v0.0.0-20260805114148-88456608a4f6 // indirect
	github.com/tklauser/go-sysconf v0.4.0 // indirect
	github.com/tklauser/numcpus v0.12.0 // indirect
	github.com/yusufpapurcu/wmi v1.2.4 // indirect
	golang.org/x/crypto v0.58.0 // indirect
	golang.org/x/exp v0.0.0-20260908205506-85c1c2202aba // indirect
)

replace github.com/Alia5/VIIPER/padrelayembed => ./internal/viiperembed
