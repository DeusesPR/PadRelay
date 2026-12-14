module padrelay.local/padrelay/bridge

go 1.27.2

require (
	github.com/Alia5/VIIPER v0.9.0
	github.com/Alia5/VIIPER/padrelayembed v0.0.0
	golang.org/x/sys v0.49.0
	padrelay.local/padrelay v0.0.0
)

require (
	golang.org/x/crypto v0.58.0 // indirect
	golang.org/x/exp v0.0.0-20260908205506-85c1c2202aba // indirect
)

replace (
	github.com/Alia5/VIIPER/padrelayembed => ../../internal/viiperembed
	padrelay.local/padrelay => ../..
)
