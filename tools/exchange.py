"""Linux side of the cross-platform editor round trip."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "linux/gui"))
import gi
gi.require_version("Gdk", "3.0")
import sharing
from profile_model import Draft, dump

root = Path(sys.argv[1])
text = (root / "Windows.json").read_text(encoding="utf-8")
assert "private.exe" not in text and "Private game title" not in text
incoming = sharing.import_windows_json_text(text)
assert not incoming.is_lossy, incoming.limitations
conf = sharing.serialize_conf_text(incoming.profile)
draft = Draft(conf, conf)
assert draft.value("l4") == "b"
draft.assign("r5", "a")
draft.record()
result = sharing.export_windows_json(sharing.parse_conf_text(dump(draft.data)), "Friends")
assert not result.is_lossy, result.limitations
(root / "Linux.json").write_text(result.text, encoding="utf-8")
