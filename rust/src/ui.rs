slint::slint! {
#[edition = "1.19"]
import { ComboBox, LineEdit, Slider, CheckBox, Palette } from "std-widgets.slint";

component Label inherits Text {
    color: #eef0f6;
    font-size: 15px;
    vertical-alignment: center;
    overflow: elide;
}
component Muted inherits Label { color: #a4adbf; font-size: 14px; }
component Key inherits Rectangle {
    in property <string> title;
    in property <bool> selected;
    in property <bool> primary;
    in property <bool> active;
    in property <bool> enabled: true;
    callback hit();
    min-height: 36px;
    min-width: caption.preferred-width + 20px;
    border-radius: 8px;
    border-width: 1px;
    border-color: active ? #69e4be : selected ? #ff7865 : touch.has-hover ? #737c91 : #343844;
    background: primary ? (touch.has-hover ? #ff9282 : #ff7665) : active ? #173d36 : selected ? #492c2e : touch.has-hover ? #303440 : #22252f;
    opacity: enabled ? 1 : 0.45;
    caption := Label { text: root.title; font-size: 14px; font-weight: 600; horizontal-alignment: center;
        color: root.primary ? #170e0c : root.active ? #70f3c8 : root.selected ? #ff9282 : #eff1f7; }
    touch := TouchArea { enabled: root.enabled; mouse-cursor: pointer; clicked => {root.hit();} }
    accessible-role: button;
    accessible-label: title;
    accessible-action-default => {if enabled {hit();}}
}
export struct Point { id: int, name: string, cx: float, cy: float, lit: bool, changed: bool }
component Deck inherits Rectangle {
    in property <image> photo;
    in property <string> title;
    in property <[Point]> points;
    in-out property <int> chosen;
    callback pick(int);
    background: @radial-gradient(circle, #222530 0%, #101116 76%);
    border-radius: 14px;
    border-width: 1px;
    border-color: #292d38;
    min-width: 370px;
    min-height: 428px;
    VerticalLayout {
        padding: 14px;
        spacing: 9px;
        Label { text: root.title; height: 34px; font-size: 19px; font-weight: 700; horizontal-alignment: center; }
        Rectangle {
            vertical-stretch: 1;
            clip: true;
            stage := Rectangle {
                width: min(parent.width * 1.23, parent.height * 800 / 450);
                height: self.width * 450 / 800;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                Image { source: root.photo; width: 100%; height: 100%; image-fit: contain; }
                for p in root.points : Rectangle {
                    x: parent.width * p.cx / 800 - self.width / 2;
                    y: parent.height * p.cy / 450 - self.height / 2;
                    width: max(17px, parent.width * 0.041);
                    height: self.width;
                    border-radius: self.width / 2;
                    border-width: 2px;
                    border-color: p.lit ? #68e7bc : root.chosen == p.id || hotspot.has-hover ? #ff7765 : transparent;
                    hotspot := TouchArea { mouse-cursor: pointer; clicked => {root.pick(p.id);} }
                }
            }
        }
        Rectangle {
            height: 132px;
            for p[i] in root.points : Key {
                x: mod(i, 6) * ((parent.width + 5px) / 6);
                y: floor(i / 6) * 44px;
                width: (parent.width - 25px) / 6;
                height: 38px;
                title: p.name;
                selected: root.chosen == p.id;
                active: p.lit;
                hit => {root.pick(p.id);}
                if p.changed : Rectangle {x: parent.width - 8px; y: 1px; width: 6px; height: 6px; border-radius: 3px; background: #ff7865;}
            }
        }
    }
}
component Field inherits VerticalLayout {
    in property <string> title;
    spacing: 6px;
    Muted { text: root.title; height: 19px; }
    @children
}
export component App inherits Window {
    init => { Palette.color-scheme = ColorScheme.dark; }
    title: "PadRelay  •  Development preview";
    icon: @image-url("../../assets/logo/padrelay-128.png");
    preferred-width: 1360px;
    preferred-height: 810px;
    min-width: 1160px;
    min-height: 720px;
    background: #14161c;
    in property <[Point]> front;
    in property <[Point]> rear;
    in property <[string]> sources;
    in property <[string]> outputs;
    in property <[string]> sets;
    in property <[string]> modes;
    in-out property <int> layer;
    in-out property <int> chosen;
    in-out property <int> output;
    in-out property <int> also;
    in-out property <int> mode;
    in-out property <int> rate;
    in-out property <int> delay;
    in property <string> status;
    in property <string> hint;
    in property <string> shortcut;
    in property <string> reserved;
    in property <string> result;
    in property <string> live-set;
    in property <string> input;
    in property <string> count;
    in property <string> meters;
    in-out property <bool> listening;
    in property <bool> dirty;
    in property <bool> playing;
    in property <bool> testing;
    in property <bool> can-play;
    in property <bool> can-undo;
    in-out property <int> player;
    in-out property <bool> creating;
    in-out property <bool> tuning;
    in-out property <string> new-name: "Custom";
    in-out property <bool> latch;
    in-out property <int> hold;
    in property <[int]> values;
    callback pick(int);
    callback command(string);
    callback change(string,int);
    callback create(string,bool,int);
    callback adjust(int,int);
    VerticalLayout {
        padding: 18px;
        spacing: 14px;
        HorizontalLayout {
            height: 46px; spacing: 10px;
            Image {width: 36px; source: @image-url("../../assets/logo/padrelay-128.png"); image-fit: contain;}
            Label {text: "PadRelay"; font-size: 25px; font-weight: 800; width: 155px;}
            Key {title: "Edit"; selected: !root.testing && !root.playing; hit => {root.command("edit");}}
            Key {title: "Test"; selected: root.testing; enabled: !root.playing; hit => {root.command("test");}}
            Key {title: "Open layout"; enabled: !root.playing; hit => {root.command("open");}}
            Key {title: "Export"; enabled: !root.playing; hit => {root.command("export");}}
            Rectangle {horizontal-stretch: 1;}
            Label {text: root.status; color: root.can-play ? #68e7bc : #b5bdcf; horizontal-alignment: right; width: 265px;}
            ComboBox {model: ["Pad 1","Pad 2","Pad 3","Pad 4"]; current-index <=> root.player; selected(s) => {root.change("player",self.current-index);} width: 110px;}
        }
        HorizontalLayout {
            height: 40px; spacing: 10px;
            Muted {text: root.playing ? "Output" : root.testing ? "Active set" : "Editing set"; width: 80px;}
            if !root.testing && !root.playing : HorizontalLayout {spacing: 4px; width: 224px; Key {title:"‹";enabled:root.layer>0;hit=>{root.change("set",root.layer - 1);}} Label {text:root.sets[root.layer];horizontal-alignment:center;horizontal-stretch:1;} Key {title:"›";enabled:root.layer + 1 < root.sets.length;hit=>{root.change("set",root.layer + 1);}}}
            if root.testing || root.playing : Label {text: root.playing ? "Xbox controller" : root.live-set; color: #68e7bc; font-weight: 700; width: 188px;}
            if !root.testing && !root.playing : Key {title: "+ New set"; hit => {root.tuning=false;root.creating=true;}}
            Muted {text: root.playing ? "Choose Edit to pause game input." : root.shortcut; horizontal-stretch: 1;}
            if !root.playing && !root.testing : Key {title: "Sticks, triggers & gyro"; selected: root.tuning; hit => {root.tuning=!root.tuning;root.creating=false;}}
        }
        HorizontalLayout {
            spacing: 12px;
            Deck {title: "Front"; photo: @image-url("../../standalone/art/front.png"); points: root.front; chosen: root.testing || root.playing ? -1 : root.chosen; pick(n) => {root.pick(n);}}
            Deck {title: "Back"; photo: @image-url("../../standalone/art/rear.png"); points: root.rear; chosen: root.testing || root.playing ? -1 : root.chosen; pick(n) => {root.pick(n);}}
            Rectangle {
                width: 328px; background: #1b1e26; border-radius: 14px;
                VerticalLayout {
                    padding: 18px; spacing: 12px;
                    if root.playing : Label {text:"Game input is on. Choose Edit to pause."; wrap: word-wrap;}
                    if root.testing : VerticalLayout {
                        spacing: 16px;
                        Label {text: "Test controls"; font-size: 22px; font-weight: 700;}
                        Label {text: "Click a control to hold it. Click again to release. Game output is off."; wrap: word-wrap; color: #b5bdcf;}
                        Field {title: "Input"; Label {text: root.input;wrap: word-wrap;}}
                        Field {title: "Mapped action"; Label {text: root.result;wrap: word-wrap; font-size: 20px; font-weight: 700;}}
                        Label {text: root.count; color: #68e7bc;}
                        Muted {text:root.meters;wrap:word-wrap;}
                        if root.testing : Key {title: "Release all & reset"; hit => {root.command("test");}}
                        Key {title: "Back to editing"; hit => {root.command("edit");}}
                    }
                    if root.creating && !root.testing && !root.playing : VerticalLayout {
                        spacing: 12px;
                        Label {text:"New action set"; font-size: 21px; font-weight: 700;}
                        Label {text:"Click or press the button that switches controls."; wrap: word-wrap;}
                        Field {title: "Shortcut"; ComboBox {model:root.sources;current-index <=> root.chosen;selected(s)=>{root.pick(self.current-index);}}}
                        Field {title:"Set name"; LineEdit {text <=> root.new-name;}}
                        CheckBox {text:"Toggle on and off";checked <=> root.latch;}
                        Field {title:"Hold delay  ·  " + root.hold + " ms"; Slider {maximum:1500;value:root.hold;changed(v)=>{root.hold=round(v/50)*50;}}}
                        Muted {text:root.hold == 0 ? "Instant switch replaces the usual press." : "A short tap keeps the usual action.";wrap:word-wrap;}
                        HorizontalLayout {spacing:6px; Key {title:"Cancel";hit=>{root.creating=false;}} Key {title:"Edit buttons";primary:true;hit=>{root.create(root.new-name,root.latch,root.hold);}}}
                    }
                    if root.tuning && !root.testing && !root.playing : VerticalLayout {
                        spacing: 12px;
                        Label {text:"Analog controls"; font-size: 21px; font-weight:700;}
                        Muted {text:"Local settings for all pads"; }
                        for item[i] in ["Stick deadzone","Stick sensitivity","Soft pull","Full pull","Gyro to right stick"] : Field {
                            title:item+"  ·  "+root.values[i]+"%";
                            Slider {maximum:i==1 || i==4 ? 300 : 100; value:root.values[i]; changed(v)=>{root.adjust(i,round(v));}}
                        }
                        CheckBox {text:"Invert right stick Y";checked:root.values[5]>0;toggled=>{root.adjust(5,self.checked?1:0);}}
                        CheckBox {text:"Enable trackpad movement";checked:root.values[6]>0;toggled=>{root.adjust(6,self.checked?1:0);}}
                        Key {title:"Done";hit=>{root.tuning=false;}}
                    }
                    if !root.testing && !root.playing && !root.creating && !root.tuning : VerticalLayout {
                        spacing: 12px;
                        ComboBox {model:root.sources;current-index <=> root.chosen;selected(s)=>{root.pick(self.current-index);}}
                        if root.reserved!="" : Label {text:root.reserved;wrap:word-wrap;color:#70e3c1;}
                        if root.reserved=="" : Key {title:"Switch sets  ·  Hold or toggle"; hit=>{root.creating=true;}}
                        if root.reserved=="" : Field {title:"Game receives"; ComboBox {model:root.outputs;current-index <=> root.output;selected(s)=>{root.change("output",self.current-index);}}}
                        if root.reserved=="" : Field {title:"Also press";ComboBox {model:root.outputs;current-index <=> root.also;enabled:root.output!=0;selected(s)=>{root.change("also",self.current-index);}}}
                        if root.reserved=="" : Field {title:"Press style";ComboBox {model:root.modes;current-index <=> root.mode;enabled:root.output!=0;selected(s)=>{root.change("mode",self.current-index);}}}
                        if root.mode==2 || root.mode==3 : Field {title:"Rapid  ·  "+root.rate+" presses/sec";Slider {minimum:1;maximum:25;value:root.rate;changed(v)=>{root.change("rate",round(v));}}}
                        if root.mode>=4 && root.mode<=6 : Field {title:"Time  ·  "+root.delay+" ms";Slider {minimum:50;maximum:3000;value:root.delay;changed(v)=>{root.change("delay",round(v/10)*10);}}}
                        if root.reserved=="" : Key {title:"Reset mapping";hit=>{root.command("reset");}}
                        if root.layer>0 : Key {title:"Remove this set";hit=>{root.command("remove");}}
                    }
                    Rectangle {vertical-stretch:1;}
                }
            }
        }
        HorizontalLayout {
            spacing: 10px; height: 46px;
            if !root.playing && !root.testing : Key {title:root.listening ? "Listening…" : "Press to edit";selected:root.listening;hit=>{root.listening=!root.listening;}}
            Label {text:root.hint; horizontal-stretch:1;wrap:word-wrap;color:#c4cadd;}
            if !root.playing : Key {title:"Undo";enabled:root.can-undo;hit=>{root.command("undo");}}
            if !root.playing : Key {title:root.dirty ? "Save changes" : "Saved";enabled:root.dirty && !root.creating;hit=>{root.command("save");}}
            Key {title:root.playing ? "Stop playing" : root.dirty ? "Save & play" : "Play";enabled:root.playing || (root.can-play && !root.creating); primary:true; hit=>{root.command(root.playing ? "edit" : "play");}}
        }
    }
}
}
