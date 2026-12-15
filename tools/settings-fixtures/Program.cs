// Writes crates/ruya-core/tests/fixtures/settings/*.json with Ruya C#'s SettingsStore:
//   <name>.json           input files (written by C#, or hand-made legacy/broken inputs)
//   <name>.loaded.json    what C# Load() makes of the input, saved again by C# Save()
using Ruya.Core.Geometry;
using Ruya.Core.Scenes;
using Ruya.Core.Settings;

// `verify <dir>`: every file there (written by Rust) must load and save back unchanged in C#.
if (args.Length == 2 && args[0] == "verify") return Verify(args[1]);

var dir = args.Length > 0 ? args[0] : "fixtures";
Directory.CreateDirectory(dir);
string P(string name) => Path.Combine(dir, name + ".json");

void Written(string name, AppSettings s) => new SettingsStore(P(name)).Save(s);
void Raw(string name, string json) => File.WriteAllText(P(name), json);
void Loaded(string name)
{
    // Load from a copy: Load moves a corrupt file to .bak.
    var tmp = Path.Combine(dir, name + ".tmp-in.json");
    File.Copy(P(name), tmp, overwrite: true);
    var s = new SettingsStore(tmp).Load();
    if (File.Exists(tmp)) File.Delete(tmp);
    if (File.Exists(tmp + ".bak")) File.Delete(tmp + ".bak");
    new SettingsStore(Path.Combine(dir, name + ".loaded.json")).Save(s);
}

Written("defaults", new AppSettings());
Written("full", new AppSettings
{
    Hotkeys = new HotkeySettings(ToggleFreeze: "Ctrl+Alt+F9", Zoom: "Ctrl+Shift+Z"),
    Placeholder = new PlaceholderSettings(PlaceholderKind.Image, @"C:\Users\presenter\Pictures\brb.png", "Back in five"),
    Colors = new FrameColors("#FF0000", "#0000FF", "#808080"),
    InkColor = "#34C759",
    InkWidth = 6.5f,
    Spotlight = new SpotlightSettings(200, 0.75f),
    Zoom = new ZoomSettings(3),
    LastRegion = new RectI(100, 200, 1280, 720),
    StartCovered = true,
    HideAudiencePreview = true,
    FollowMe = true,
    TileLayoutMode = TileLayoutMode.Arranged,
    PanelPosition = new PointI(-1800, 640),
    StripTop = 300,
    Scenes = new([
        Scene.ForRegion("Region 1280×720", new RectI(0, 0, 1280, 720)),
        Scene.ForWindow("Slides – Q4 review", "POWERPNT.EXE", "PPTFrameClass", "Q4 review.pptx - PowerPoint", new CropInsets(0, 120, 0, 0)),
        new Scene("Ünïcödé “quotes” & <tags>", SceneKind.Window, Exe: "msedge.exe", WindowClass: "Chrome_WidgetWin_1", Title: "Edge"),
    ]),
});
Loaded("defaults");
Loaded("full");

// Hand-made inputs: what older versions, hand edits and accidents leave behind.
Raw("empty-object", "{}");
Raw("partial", """
{
  "inkWidth": 400,
  "spotlight": { "radius": 5, "dim": 2 },
  "zoom": { "level": 9 },
  "placeholder": { "kind": "Video" },
  "hotkeys": { "zoom": "Ctrl+9" },
  "tileLayoutMode": "Arranged",
  "scenes": [
    { "name": "", "kind": "Region", "region": { "x": 1, "y": 2, "width": 300, "height": 200 } },
    { "name": "no size", "kind": "Region", "region": { "x": 1, "y": 2, "width": 0, "height": 200 } },
    { "name": "no exe", "kind": "Window", "windowClass": "X" },
    { "name": "win", "kind": "Window", "exe": "a.exe", "windowClass": "A" }
  ],
  "unknownFutureSetting": true
}
""");
Raw("nulls", """{ "hotkeys": null, "spotlight": null, "zoom": null, "placeholder": null, "colors": null, "inkColor": null, "scenes": null }""");
Raw("legacy-hotkeys", """{ "hotkeys": { "live": "Ctrl+Alt+Shift+L", "frozen": "Ctrl+Alt+Shift+F", "covered": "Ctrl+Alt+F12", "clearInk": "Ctrl+Alt+Shift+X" } }""");
Raw("old-defaults", """{ "hotkeys": { "toggleFreeze": "Win+Alt+Space", "toggleCover": "Win+Alt+H", "clearInk": "Win+Alt+X" } }""");
Raw("old-defaults-clash", """{ "hotkeys": { "toggleFreeze": "Win+Alt+Space", "toggleCover": "Win+Alt+H", "clearInk": "Win+Alt+X", "zoom": "Win+Alt+S" } }""");
Raw("old-defaults-v1", """{ "hotkeyDefaultsVersion": 1, "hotkeys": { "toggleFreeze": "Win+Alt+Space" } }""");
Raw("ten-scenes", "{ \"scenes\": [" + string.Join(",", Enumerable.Range(1, 10).Select(i =>
    $$"""{ "name": "S{{i}}", "kind": "Region", "region": { "x": 0, "y": 0, "width": {{i}}0, "height": 10 } }""")) + "] }");
Raw("corrupt", """{ "hotkeys": { "zoom": "Ctrl+1" """);
foreach (var n in new[] { "empty-object", "partial", "nulls", "legacy-hotkeys", "old-defaults", "old-defaults-clash", "old-defaults-v1", "ten-scenes", "corrupt" })
    Loaded(n);
Console.WriteLine($"fixtures written to {dir}");
return 0;

static int Verify(string dir)
{
    int bad = 0, n = 0;
    foreach (var file in Directory.GetFiles(dir, "*.json").Order())
    {
        // Load and save a copy, then compare with what Rust wrote.
        var copy = Path.Combine(Path.GetTempPath(), "ruya-verify-" + Path.GetFileName(file));
        File.Copy(file, copy, overwrite: true);
        var store = new SettingsStore(copy);
        store.Save(store.Load());
        bool same = File.ReadAllBytes(copy).AsSpan().SequenceEqual(File.ReadAllBytes(file));
        n++;
        if (!same) { bad++; Console.WriteLine($"DIFF {Path.GetFileName(file)}: C# does not read it back unchanged"); }
    }
    Console.WriteLine(bad == 0 ? $"OK: C# reads all {n} Rust-written files back unchanged" : $"{bad} of {n} differ");
    return bad == 0 && n > 0 ? 0 : 1;
}
