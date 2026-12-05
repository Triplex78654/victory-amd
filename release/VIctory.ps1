# VIctory launcher: detects the PC, picks settings for a steady 30 fps, runs the game.
# Settings live in victory.ini beside this file; every run writes logs\run-<time>.log and settings-<time>.txt.
param([switch]$NoGui, [switch]$Warm)
$ErrorActionPreference = 'Stop'
# The .cmd starts PowerShell in a visible console with -NoExit, so that if anything fails before the
# window opens the error stays on screen. Once this script runs, hide that console.
Add-Type -Namespace VIctoryLauncher -Name Con -MemberDefinition '[DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow(); [DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr h, int c);'
if (-not $NoGui -and -not $Warm) { [void][VIctoryLauncher.Con]::ShowWindow([VIctoryLauncher.Con]::GetConsoleWindow(), 0) }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$Root = $PSScriptRoot
# Release zip: victory.exe beside this script; a dev checkout: the cargo build.
$ExeRel = if (Test-Path -LiteralPath (Join-Path $Root 'victory.exe')) { 'victory.exe' } else { '..\target\release\victory.exe' }
$Exe = Join-Path $Root $ExeRel
# Saves and shader cache outside the release folder: they outlive updates and need no write access there.
$DataDir = Join-Path $env:LOCALAPPDATA 'victory\data'
$CacheDir = Join-Path $env:LOCALAPPDATA 'victory\cache'
$Ini = Join-Path $Root 'victory.ini'
$Repo = 'eikkapine/victory-amd'
$GameExeName = 'game_scarlett_master.exe'
$TitleId = '7952987A'
$Version = if (Test-Path "$Root\version.txt") { (Get-Content "$Root\version.txt" -Raw).Trim() } else { '' }

function Show-Msg($text, $buttons = 'OK', $icon = 'Information') { [Windows.Forms.MessageBox]::Show($text, 'VIctory', $buttons, $icon) }

# ---------- hardware ----------
function Get-Hardware {
    $gpus = Get-CimInstance Win32_VideoController | Where-Object { $_.Name -match 'AMD|Radeon' -and $_.Name -notmatch 'Graphics$' }
    if (-not $gpus) { $gpus = Get-CimInstance Win32_VideoController }
    $gpu = $gpus | Select-Object -First 1
    $name = $gpu.Name
    # Real VRAM size: Win32_VideoController caps at 4 GB, the driver key has the 64-bit value.
    # Only the driver key of the chosen GPU counts (another card may be bigger).
    $vram = 0
    Get-ChildItem 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}' -ErrorAction SilentlyContinue | ForEach-Object {
        $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
        $v = $p.'HardwareInformation.qwMemorySize'
        if ($p.DriverDesc -eq $name -and $v -and [uint64]$v -gt $vram) { $vram = [uint64]$v }
    }
    $warn = @()
    if (-not $vram -and $gpu.AdapterRAM) { $vram = [uint64]$gpu.AdapterRAM; $warn += 'VRAM read from WMI, may show max 4 GB' }
    if (-not $vram) { $warn += 'VRAM unknown, Auto uses Low' }
    $gen = switch -Regex ($name) {
        'RX\s*9\d{3}' { 'RDNA4' } 'RX\s*7\d{3}' { 'RDNA3' } 'RX\s*6\d{3}' { 'RDNA2' } default { 'Unknown' }
    }
    if ($gen -eq 'Unknown') { $warn += 'GPU not recognized (needs AMD RX 6000 or newer)' }
    [pscustomobject]@{
        Gpu = $name; Gen = $gen
        VramGB = [math]::Round($vram / 1GB)
        RamGB = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB)
        Threads = [Environment]::ProcessorCount
        Cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
        Warning = $warn -join '; '
    }
}

# ---------- settings ----------
$Defaults = [ordered]@{
    GameDir = ''; Quality = 'Auto'; Resolution = 'Auto'; Console = 'Auto'; FrameRate = 'Locked 30'; RayTracing = 'Off'
    Window = 'Borderless'; Overlay = 'Off'; Mouse = 'On'; Performance = 'Off'; Upscaler = 'Auto'; UpscaleQuality = 'Performance'; FrameGen = 'Off'; Precompile = 'On'; Ultrawide = 'Off'; SkipIntro = 'Off'; Detail = 'Stock'; Extra = ''
    # Engine graphics (patches of the title's own settings, each checked byte for byte; Stock leaves it alone).
    ShadowRes = 'Stock'; Cascades = 'Stock'; ShadowDist = 'Stock'; SmallShadows = 'Stock'; Volumetric = 'Stock'; Trees = 'Stock'
    Tessellation = 'Stock'; Foliage = 'Stock'; WorldDist = 'Stock'; VehicleDetail = 'Stock'; StreamPool = 'Stock'; TextureMax = 'Auto'; MouseSens = 'Default'
}
function Load-Settings {
    $s = [ordered]@{}; foreach ($k in $Defaults.Keys) { $s[$k] = $Defaults[$k] }
    if (Test-Path $Ini) { Get-Content $Ini | Where-Object { $_ -match '^(\w+)=(.*)$' } | ForEach-Object { $s[$Matches[1]] = $Matches[2] } }
    if (-not $s.GameDir) {
        foreach ($d in @((Split-Path $Root), $Root)) { if (Test-Path -LiteralPath (Join-Path $d $GameExeName)) { $s.GameDir = $d; break } }
    }
    $s
}
function Save-Settings($s) { $s.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" } | Set-Content $Ini -Encoding UTF8 }

# Proven base (RAZDA4A-XEN balanced profile): every tier starts here.
$Base = [ordered]@{
    VICTORY_FSR_PC = 1; VICTORY_AMBIENT = 0.75; VICTORY_AMBIENT_AIR = 1.5; VICTORY_AMBIENT_REFLECT = 1.0; VICTORY_SCALAR_SPLITS = 0
    VICTORY_FRAMEGEN_AHEAD = 1; VICTORY_FRAMEGEN_HUDLESS = 1; VICTORY_COMPUTE_WAIT_MS = 5000; VICTORY_COMPUTE_LATE_WAIT_MS = 400
    VICTORY_HELPER_PRIORITY = 1; VICTORY_SUBMIT_FRAMES = 2; VICTORY_CARD_STEPS = 2; VICTORY_PLACED_ORDER = 1; VICTORY_FETCH_CHECK = 1
    VICTORY_TEXTURE_NO_WAIT = 1; VICTORY_TEXTURE_LOOK_MS = 350; VICTORY_RELAY = 2; VICTORY_WIDE_BACK = 1; VICTORY_WIDE_SPIN = 100
    VICTORY_CARD_REHASH_RUNS = 1; VICTORY_JOIN_COPIES = 1; VICTORY_JOIN_BARRIERS = 1; VICTORY_UP_QUEUE = 1; VICTORY_INDIRECT_WINDOW = 0
    VICTORY_RELAY_COPY = 1; VICTORY_INDIRECT_BATCH = 1; VICTORY_MAP_THREADS = 1; VICTORY_CARD_AWAKE = 1; VICTORY_SHOW_AFTER = 1
    VICTORY_KEEP_SHOWN = 2; VICTORY_TEXTURE_AWAY_MS = 10000; VICTORY_THIN = 1; VICTORY_THIN_THREADS = 4; VICTORY_LAND_THREADS = 3
    VICTORY_LAND_SKIP = 1; VICTORY_JOIN_PARTS = 16; VICTORY_UPLOAD_AHEAD = 1; VICTORY_HOLES_ONCE = 30; VICTORY_FILE_CACHE = 1
    # GPU writes stay on the card (fast); the CPU's own stores go up dword by dword so they never
    # overwrite what shaders wrote beside them (corrupted meshes otherwise). A larger minimum size
    # also avoids that, but its copy-backs are much slower.
    VICTORY_WC_NO_BACK = 1; VICTORY_WC_KEEP_STORES = 1
    VICTORY_CLOSED_PLAN = 1; VICTORY_PORT_JOURNAL = 1; VICTORY_PORT_GUARD = 1; VICTORY_PORT_DESCRIPTORS = 1
    VICTORY_SWEEP_ASYNC = 1; VICTORY_LIBRARY = 1; VICTORY_LIBRARY_STORE_LATER = 1; VICTORY_LIBRARY_SAVE_S = 60; VICTORY_PIPELINE_BOOK = 1
    VICTORY_PIPELINE_WORKERS = 4; VICTORY_RESIDENCY = 1; VICTORY_SEGMENT_TIGHT = 92; VICTORY_STAGING_IDLE_MS = 1500
    VICTORY_WINDOW_IDLE_MS = 2500; VICTORY_SCRATCH_SPARE_MB = 128; VICTORY_READ_KEEP_MB = 16; VICTORY_WAIT_RESIDENT = 'textures'
    VICTORY_KEEP_FREED = 0; VICTORY_LIST_IDLE_MOST = 1024; VICTORY_LIST_IDLE_TRIM_S = 60; VICTORY_LATE_WAIT_LISTS = 160
    VICTORY_BURY_LAG = 4; VICTORY_SNAPSHOT_POOL = 32; VICTORY_MEMORY_MAP = 0; VICTORY_FILE_PHYSICAL = 'auto'
    VICTORY_STAGING_BAR = 0; VICTORY_SEND_BAR = 0
    VICTORY_VIEW_HEAP_BITS = 22          # hazza: larger descriptor heap so dense scenes never refuse draws
    VICTORY_SKIP_PIPELINES = '240cb516c1af0bc3'   # RDNA4 driver crash in one hair-shadow shader
    VICTORY_KBM_PC = 1; VICTORY_PANEL = 1
    # Game buffers used in place on the card instead of copied back every frame (far less copy
    # time per frame), FSR 4 Performance, title-thread fill.
    VICTORY_PORT_CONSTANTS = 1; VICTORY_PORT_ALL = 1; VICTORY_CARD_BUFFERS_MIN_MB = 1; VICTORY_WINDOW_KB = 512
    # Constant views read in place, not copied into each list's scratch (less shared memory).
    VICTORY_PORT_CBV = 1
    # Texture queue counted for the panel every 16th frame only (A/B 2026-12-05: about +3.5% fps).
    VICTORY_TEXTURE_CENSUS_SKIP = 1
    # The 4 GiB physical allocation as 256 MB sections: Windows' large-page rebuild walks far fewer views (A/B 2026-12-05: +5-8% fps, near no frames over 100 ms).
    VICTORY_PHYSICAL_CHUNK_MB = 256
    # The upscaler's own sharpening (RCAS) at 0.8: the title asks for none and the picture is soft at 1080p (shots 2026-12-05, fps the same).
    VICTORY_FSR_SHARPNESS = 0.8
    VICTORY_FSR_4K = 'performance'; VICTORY_FILL_TITLE = 2
    # mimalloc gives freed memory back at once instead of holding it: steadier frames, lower peak RAM.
    MIMALLOC_PURGE_DELAY = 0; MIMALLOC_ARENA_EAGER_COMMIT = 0
    # Windows in CPU-mapped card memory: the default policy lets them grow until the GPU slows down; capped.
    VICTORY_WINDOWS_BAR_MB = 1024; VICTORY_CARD_WINDOWS_MB = 2560
}

# Tier: what this PC gets. Returns env overrides and a one-line summary.
function Get-Tier($hw, $s, [bool]$NoMod = $false) {
    $e = [ordered]@{}
    $q = $s.Quality
    if ($q -eq 'Auto') { $q = if ($hw.VramGB -ge 16) { 'High' } elseif ($hw.VramGB -ge 12) { 'Medium' } else { 'Low' } }
    switch ($q) {
        # Leave headroom under the VRAM budget: Windows can shrink the budget during play, and what
        # does not fit spills into system RAM, where the GPU reads it slowly over PCIe (textures load
        # late or stay black). Texture room/keep and window caps below the base's policy corrupted textures.
        'High'   { $e.VICTORY_TEXTURE_MAX = 1024; $e.VICTORY_CARD_BUFFERS_MB = 512 }
        # Medium (12 GB, measured on an RX 6750 XT): the room kept for buffer copies and targets that
        # never came held textures 1.5 GB under their line (1,800 black a minute standing); with it
        # gone and the code's own room (91 %): none, 17.5 fps. Blurry rather than black when full.
        'Medium' { $e.VICTORY_TEXTURE_MAX = 1024; $e.VICTORY_TEXTURE_KEEP_PERCENT = 60
                   $e.VICTORY_CARD_BUFFERS_MB = 512; $e.VICTORY_CARD_WINDOWS_MB = 768; $e.VICTORY_CARD_WINDOWS_PERCENT = 70
                   $e.VICTORY_CARD_ROOM_FOR_TARGETS_MB = 0; $e.VICTORY_PRESSURE_LEVELS = 3
                   $e.VICTORY_ASK_NORESET = 1; $e.VICTORY_ASK_SPREAD = 1; $e.VICTORY_TEXTURE_DUE_CURSOR = 1 }
        'Low'    { # fits 8 GB cards (RX 7600 / RX 6600)
                   $e.VICTORY_TEXTURE_MAX = 512; $e.VICTORY_TEXTURE_KEEP_PERCENT = 40; $e.VICTORY_TEXTURE_ROOM_PERCENT = 65
                   $e.VICTORY_TEXTURE_STAGE_MB = 64; $e.VICTORY_CARD_BUFFERS_MIN_KB = 128; $e.VICTORY_CARD_BUFFERS_MB = 768
                   $e.VICTORY_CARD_ROOM_FOR_TARGETS_MB = 2048; $e.VICTORY_SEGMENT_TIGHT = 85; $e.VICTORY_WINDOW_BUDGET_MB = 96
                   $e.VICTORY_CARD_WINDOWS_MB = 384; $e.VICTORY_CARD_WINDOWS_PERCENT = 65 }
    }
    # RAM: every PC gets the lean pools. The game's own memory is backed by a file on the SSD only on
    # PCs under 24 GB (less commit, at the cost of disk reads): on 32 GB it went out to disk and came
    # back while the world streamed in, frames of 200+ ms while moving.
    if ($hw.RamGB -lt 24) { $e.VICTORY_FILE_PHYSICAL = 1 } else { $e.VICTORY_FILE_PHYSICAL = 0 }
    # 128 idle host lists overflowed every frame (~10 lists, ~3 preludes, ~140 card buffers remade per frame,
    # 23-38 ms of creation); 1024 on 24 GB+ PCs: none remade, submitting thread 41 -> 36 ms, same RAM (2026-12-02).
    if ($hw.RamGB -ge 24) { $e.VICTORY_LIST_IDLE_MOST = 1024 } else { $e.VICTORY_LIST_IDLE_MOST = 128 }
    # mimalloc purging freed pages at once (delay 0) cost ~48k page faults/s; 1 s on 24 GB+ PCs: ~16-20k/s,
    # kernel time -0.1 to -0.4 core, ~0.5 GB more RAM, same fps (2026-12-02).
    if ($hw.RamGB -ge 24) { $e.MIMALLOC_PURGE_DELAY = 1000 }
    $e.VICTORY_LIST_IDLE_TRIM_S = 30
    # 256 lists in the air on 24 GB+ PCs: no submit-thread wait (was 2-10 ms/frame at 128), fps same or +3% (2026-12-04).
    if ($hw.RamGB -ge 24) { $e.VICTORY_LATE_WAIT_LISTS = 256 } else { $e.VICTORY_LATE_WAIT_LISTS = 128 }
    $e.VICTORY_SNAPSHOT_POOL = 24; $e.VICTORY_STAGING_MAX_MB = 96
    $e.VICTORY_STAGING_IDLE_MS = 1000; $e.VICTORY_WINDOW_IDLE_MS = 2000
    # Copies of title memory in the card's memory nothing read for 30 s go (they were kept ten minutes): beach
    # save, RX 9070 XT, VRAM 11.7-11.8 -> 11.1 GB and 0.3 GB less RAM, fps the same (2 runs).
    $e.VICTORY_CARD_WINDOW_IDLE_MS = 30000
    $e.VICTORY_READ_KEEP_MB = 8
    # Upload spares stay 128 MB: at 8/24 MB every frame made its upload memory anew (~330 buffers a
    # second, GBs zeroed), which cost p10 fps and slow frames and raised peak RAM, not lowered it.
    $e.VICTORY_SEND_SPARE_MB = 128; $e.VICTORY_SCRATCH_SPARE_MB = 128
    # The hair-shadow shader crashes the RDNA4 driver only: other cards draw it (RDNA2 run 2026-12-05 131501, no crash).
    if ($hw.Gen -ne 'RDNA4') { $e.Remove('VICTORY_SKIP_PIPELINES') }
    # CPU: worker threads by core count (6-core parts keep 2 pipeline workers, the game needs the rest).
    $t = $hw.Threads
    $e.VICTORY_PIPELINE_WORKERS = [math]::Max(2, [math]::Min(6, [int]($t / 4)))
    # List translation: more threads on big CPUs (4 cannot keep up there), fewer on smaller ones.
    if ($t -ge 16) { $e.VICTORY_THIN_THREADS = 8; $e.VICTORY_LAND_THREADS = 4 }
    elseif ($t -ge 12) { $e.VICTORY_THIN_THREADS = 6 }
    if ($t -lt 12) { $e.VICTORY_THIN_THREADS = 4; $e.VICTORY_LAND_THREADS = 2; $e.VICTORY_JOIN_PARTS = 12 }
    if ($t -le 12) { $e.VICTORY_HELPER_PRIORITY = 0; $e.VICTORY_SUBMIT_FRAMES = 1 }

    # Console profile: Series X (less flicker, fuller LODs) needs 32 GB RAM and a 16 GB card;
    # Series S makes the title itself use less memory (16 GB RAM PCs).
    $cp = $s.Console -replace ' \(.*$', ''
    # Auto is Series S: Series X halves fps while driving (same build: 16.5 vs 30.0 median); pick it by hand.
    if ($cp -eq 'Auto') { $cp = 'Series S' }
    $console = if ($cp -eq 'Series X') { 'series-x' } else { 'series-s' }
    # FSR 4K swaps in a Series X frontend: with Series S the title exits at start.
    if ($console -eq 'series-s') { $e.VICTORY_FSR_4K = '0' }
    # Output size. Each profile has its own: Series S 1080p (PC FSR from 720p), Series X 4K (PC FSR to 4K); the
    # title ignores the size DXGI reports. Another size, or an ultrawide monitor, is made by the VI-Ultrawide mod
    # (Get-ResolutionMod): the game renders at it and lays out its HUD for it, with its own upscaler (its FSR only
    # has tables for the profile's own size, so the PC FSR and frame generation are not used then).
    $natural = if ($console -eq 'series-x') { '4K' } else { '1080p' }
    $pick = $s.Resolution
    $size = $null
    if (-not $NoMod) {
        # (A saved 'Auto' from v2026.11.30.3-.6 counts as Off: the mod can break the pause map.)
        if ($s.Ultrawide -eq 'On' -and (Test-WideScreen)) {
            $pb = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
            $size = "$($pb.Width)x$($pb.Height)"
        } elseif ($pick -in '1080p', '1440p', '4K' -and $pick -ne $natural) {
            $size = switch ($pick) { '4K' { '3840x2160' } '1440p' { '2560x1440' } default { '1920x1080' } }
        }
    }
    $custom = [bool]$size
    # Series X: the PC FSR (and frame generation) upscale to the mod's size too (victory.exe selects FidelityFX
    # after the mod patched). Series S: its FSR only knows 1080p, so the game's own upscaler runs there.
    $ownUp = $custom -and $console -ne 'series-x'
    if ($custom) {
        $e.VICTORY_DISPLAY_MODE = $size
        $e.VICTORY_ULTRAWIDE_DLL = $UwDll
        if ($ownUp) { $e.VICTORY_FSR_4K = '0' }
        $res = "$size $cp"
    } else {
        # (What DXGI reports, for the window: 1440p on 16 GB+ cards with Auto, as before.)
        $dm = if ($pick -eq 'Auto') { if ($hw.VramGB -ge 16) { '1440p' } else { '1080p' } } else { $pick }
        $e.VICTORY_DISPLAY_MODE = switch ($dm) { '4K' { '3840x2160' } '1440p' { '2560x1440' } default { '1920x1080' } }
        $res = "$natural $cp"
    }

    # Upscaler: FSR 4 (RDNA4 / RX 9000) or FSR 3.1 (any card) at the chosen quality; Off = the game's own.
    $up = ($s.Upscaler -replace ' \(.*$', '')
    if ($up -eq 'Auto') { $up = if ($hw.Gen -in 'RDNA4', 'RDNA3', 'RDNA2') { 'FSR 4' } else { 'FSR 3' } }
    # FSR 4: RX 9000 always; RX 7000 / RX 6000 with a 2026 driver (AMD's INT8 FSR 4.1). The runtime asks the
    # driver and falls back to FSR 3.1 by itself when the card is not offered FSR 4 (said in the log).
    if ($up -eq 'FSR 4' -and $hw.Gen -notin 'RDNA4', 'RDNA3', 'RDNA2') { $up = 'FSR 3' }
    if ($up -eq 'Off') { $e.VICTORY_FSR_4K = '0'; $e.VICTORY_FSR_PC = 0 }
    else {
        if ($up -eq 'FSR 3') { $e.VICTORY_FSR_VERSION = 3 }
        if ($e.VICTORY_FSR_4K -ne '0') { $e.VICTORY_FSR_4K = $s.UpscaleQuality.ToLower() }
    }
    # Frame generation needs the PC upscaler. FG 4 (ML) on RDNA2-4: the game falls back to FG 3 itself when the driver lacks it.
    $fg = ($s.FrameGen -replace ' \(.*$', '')
    # FG 4 (ML) is the driver's, RX 9000 only: on RX 6000/7000 it is refused and the game uses FG 3 itself.
    if ($fg -eq 'Auto') { $fg = if ($hw.Gen -eq 'RDNA4') { 'FSR 4 FG' } else { 'FSR 3 FG' } }
    if ($s.FrameRate -eq 'Locked 30 + Frame Gen' -and $fg -eq 'Off') { $fg = 'FSR 3 FG' }
    if ($fg -eq 'FSR 4 FG' -and $hw.Gen -notin 'RDNA4', 'RDNA3', 'RDNA2') { $fg = 'FSR 3 FG' }
    if ($up -eq 'Off') { $fg = 'Off' }
    if ($ownUp) {
        # The game's own upscaler at this size (see the output size above): no PC FSR, no frame generation.
        $fg = 'Off'; $e.VICTORY_FIDELITYFX_FRAMEGEN = 0
        $up = "game's own upscaler (PC FSR at this size: Series X)"
    }
    $res = "$res, $up"
    if ($fg -ne 'Off') { $res = "$res + $fg" }
    switch ($s.FrameRate) {
        'Locked 30'              { $e.VICTORY_FRAME_INTERVAL_MS = 33.333; $e.VICTORY_FIDELITYFX_FRAMEGEN = 0; $e.VICTORY_VSYNC = 0; $e.VICTORY_ALLOW_TEARING = 1 }
        'Locked 30 + Frame Gen'  { $e.VICTORY_FRAME_INTERVAL_MS = 33.333; $e.VICTORY_FIDELITYFX_FRAMEGEN = 1; $e.VICTORY_VSYNC = 0; $e.VICTORY_ALLOW_TEARING = 1 }
        'Uncapped (unstable)'    { $e.VICTORY_FRAME_INTERVAL_MS = 16.667; $e.VICTORY_FIDELITYFX_FRAMEGEN = 0; $e.VICTORY_VSYNC = 0; $e.VICTORY_ALLOW_TEARING = 1 }
    }
    $e.VICTORY_FIDELITYFX_FRAMEGEN = switch ($fg) { 'FSR 3 FG' { 1 } 'FSR 4 FG' { 4 } default { 0 } }
    # AMD Anti-Lag 2 without frame generation (it needs the SDK's frame signals there): less delay from a key to
    # the screen, same fps (RDNA2 A/B 2026-12-05); nothing happens on a card or driver without it.
    if ($fg -eq 'Off' -and $hw.Gpu -match 'AMD|Radeon') { $e.VICTORY_ANTILAG2 = 1 }
    switch ($s.RayTracing) { 'Software' { $e.VICTORY_BVH_BUILDER = 1 } }
    $e.VICTORY_WINDOW_MODE = if ($s.Window -eq 'Borderless') { 'borderless' } else { 'windowed' }
    if ($s.Mouse -eq 'Off') { $e.VICTORY_KBM_PC = 0 }
    if ($s.Overlay -eq 'Off') { $e.VICTORY_PANEL = 0 }
    # Performance mode: less memory (RAM, VRAM, shared GPU memory) and steadier frames for some picture:
    # smaller textures, native output instead of FSR to 4K, tight pools.
    if ($s.Performance -eq 'On') {
        $e.VICTORY_TEXTURE_MAX = 512; $e.VICTORY_FSR_4K = '0'
        $e.VICTORY_STAGING_MAX_MB = 96
        $e.VICTORY_READ_KEEP_MB = 8; $e.VICTORY_LIST_IDLE_MOST = 128
        # On Series X the PC upscaler only runs as FSR to 4K, so with it off there is no FSR and no frame gen.
        if ($console -eq 'series-x' -and $up -ne 'Off') {
            $e.VICTORY_FIDELITYFX_FRAMEGEN = 0
            $res = "$cp, native (performance mode turns FSR and frame gen off on Series X)"
        }
        $res = "$res, performance mode"
    }   # F3 still shows it
    # Opt-in startup video skipping, using the runtime's existing Bink fast-forward support.
    $e.VICTORY_SKIP_INTRO = if ($s.SkipIntro -eq 'On') { 1 } else { 0 }
    # Detail distance: the engine's own LOD distance and small-object cull (patched in the title, checked byte for byte).
    # Each draw costs the CPU ~12 us here, so fewer objects far away is more fps.
    switch ($s.Detail -replace ' \(.*$', '') {
        'Reduced' { $e.VICTORY_LOD_SCALE = 0.35; $e.VICTORY_SMALL_CULL = 2.5; $res = "$res, reduced detail distance" }
        'Low'     { $e.VICTORY_LOD_SCALE = 0.25; $e.VICTORY_SMALL_CULL = 3.5; $res = "$res, low detail distance" }
    }
    # Engine graphics column: the runtime's verified title patches (crates/victory-loader/src/engine.rs).
    $first = { param($v) "$v" -replace ' .*$', '' }   # 'Stock (4)' -> 'Stock', '1280 (low)' -> '1280'
    $tweaks = 0
    $v = & $first $s.ShadowRes;     if ($v -ne 'Stock') { $e.VICTORY_LOW_SHADOWS = $v; $tweaks++ }
    $v = & $first $s.Cascades;      if ($v -ne 'Stock') { $e.VICTORY_SHADOW_CASCADES = $v; $tweaks++ }
    if ($s.ShadowDist -like 'Short*')  { $e.VICTORY_SHADOW_DIST = 'min'; $tweaks++ }
    if ($s.SmallShadows -eq 'Off')     { $e.VICTORY_GRASS_SHADOWS = 0; $e.VICTORY_SHADOW_EXTRAS = 0; $tweaks++ }
    $v = & $first $s.Volumetric;    if ($v -ne 'Stock') { $e.VICTORY_VOLUMETRIC_QUALITY = $v.ToLower(); $tweaks++ }
    $v = & $first $s.Trees;         if ($v -ne 'Stock') { $e.VICTORY_TREE_QUALITY = $v.ToLower(); $tweaks++ }
    if ($s.Tessellation -eq 'Low')     { $e.VICTORY_TESS_LOW = 1; $e.VICTORY_TREE_TESS = 0; $tweaks++ }
    if ($s.Foliage -eq 'Low')          { $e.VICTORY_FOLIAGE_TIER = 'low'; $tweaks++ }
    switch -Regex ($s.WorldDist)     { '^75' { $e.VICTORY_WORLD_DIST_SCALE = 0.75; $tweaks++ } '^50' { $e.VICTORY_WORLD_DIST_SCALE = 0.5; $tweaks++ } }
    switch -Regex ($s.VehicleDetail) { '^Reduced' { $e.VICTORY_VEHICLE_LOD_BIAS = 1.0; $tweaks++ } '^Low' { $e.VICTORY_VEHICLE_LOD_BIAS = 2.0; $tweaks++ } }
    $v = & $first $s.StreamPool;    if ($v -ne 'Stock') { $e.VICTORY_STREAM_POOL_MB = $v; $tweaks++ }
    $v = & $first $s.TextureMax;    if ($v -ne 'Auto')  { $e.VICTORY_TEXTURE_MAX = $v }
    $v = & $first $s.MouseSens;     if ($v -ne 'Default') { $e.VICTORY_MOUSE_SENS = $v }
    if ($tweaks) { $res = "$res, $tweaks engine tweak$(if ($tweaks -gt 1) { 's' })" }
    # Advanced switches: KEY=value pairs separated by ';' (values may contain spaces).
    foreach ($kv in ($s.Extra -split ';')) { if ($kv.Trim() -match '^((?:VICTORY|MIMALLOC)_\w+)=(.*)$') { $e[$Matches[1]] = $Matches[2].Trim() } }
    [pscustomobject]@{ Env = $e; Console = $console; Summary = "$q quality, $res, $($s.FrameRate)" }
}

function Set-GameEnv($s, $tier) {
    Get-ChildItem env: | Where-Object Name -match '^(VICTORY|MIMALLOC)_' | ForEach-Object { Remove-Item "env:$($_.Name)" }
    $env:VICTORY_GAME_DIR = $s.GameDir
    $env:VICTORY_CACHE_DIR = $CacheDir; $env:VICTORY_DATA_DIR = $DataDir; $env:VICTORY_FIDELITYFX_DIR = "$Root\fidelityfx"
    $env:VICTORY_LOG = 'info'
    foreach ($m in @($Base, $tier.Env)) { foreach ($k in $m.Keys) { Set-Item "env:$k" ([string]$m[$k]) } }
}

# Checks shared by Play and Warm Shaders; says why when something is missing.
function Test-Ready($s) {
    if (-not (Test-Path -LiteralPath $Exe)) { Show-Msg "victory.exe is missing from $Root.`nExtract the release zip again (some antivirus tools quarantine it)." 'OK' 'Error' | Out-Null; return $false }
    if (-not $s.GameDir -or -not (Test-Path -LiteralPath (Join-Path $s.GameDir $GameExeName))) { Show-Msg "Pick the game folder first (the one with $GameExeName)." 'OK' 'Warning' | Out-Null; return $false }
    $running = @(Get-Process victory -ErrorAction SilentlyContinue)
    if ($running) {
        # A first launch can sit without a window for minutes while shaders compile, or hang; offer a way out.
        if ((Show-Msg "The game is already running (it may still be starting, or be stuck with no window).`n`nEnd it and start again?" 'YesNo' 'Question') -ne 'Yes') { return $false }
        $running | Stop-Process -Force -ErrorAction SilentlyContinue
        $running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
    }
    $true
}

# No saves in $DataDir yet: offer the newest saves of the old layout, <release>\data, in this folder or a
# sibling one (an older VIctory release next to this one). Copies, never moves.
function Copy-OldSaves {
    $rel = "data\$TitleId\saves"
    if (Test-Path -LiteralPath (Join-Path $DataDir "$TitleId\saves")) { return }
    $old = Get-ChildItem -LiteralPath (Split-Path $Root) -Directory -ErrorAction SilentlyContinue |
        Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName $rel) } |
        Sort-Object { (Get-Item -LiteralPath (Join-Path $_.FullName $rel)).LastWriteTime } -Descending | Select-Object -First 1
    if (-not $old) { return }
    if ((Show-Msg "No saves in this folder yet. Copy your saves from`n$($old.FullName)?" 'YesNo' 'Question') -ne 'Yes') { return }
    New-Item -ItemType Directory -Force (Join-Path $DataDir $TitleId) | Out-Null
    Copy-Item -LiteralPath (Join-Path $old.FullName $rel) (Join-Path $DataDir $TitleId) -Recurse
}

# Ultrawide: on a monitor wider than 16:9 the community mod VI-Ultrawide (resolution, FOV, HUD) is fetched once
# from its own GitHub release, pinned and hash-checked, into ultrawide\. Not shipped with us. victory.exe loads it
# itself once the game is mapped (VICTORY_ULTRAWIDE_DLL): as a dxgi.dll beside the exe it starts too early, takes the
# AMD driver for the game and patches nothing.
$UwUrl = 'https://github.com/outcome/VI-Ultrawide/releases/download/v0.1.5/dxgi.dll'
$UwSha = 'A2FAC3F1BA58221868A5B5AAF85B8A532046F12987FD6A045A8B79D28103D2DC'
$UwDir = Join-Path $Root 'ultrawide'
$UwDll = Join-Path $UwDir 'vi-ultrawide.dll'
function Test-WideScreen {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $b.Width / [double]$b.Height -gt 1.85
}
# The mod for `$size` ("WxH"): fetched once (pinned, hash-checked) and its options file told the size. $false:
# not there (offline, refused); the game then runs at the profile's own size.
function Get-ResolutionMod($size) {
    # An old copy beside the exe (earlier test builds) would load too early: move it into the folder.
    $old = Join-Path $Root 'dxgi.dll'
    if ((Test-Path -LiteralPath $old) -and (Get-FileHash -LiteralPath $old -Algorithm SHA256).Hash -eq $UwSha) {
        New-Item -ItemType Directory -Force $UwDir | Out-Null
        Move-Item -LiteralPath $old -Destination $UwDll -Force
    }
    if (-not (Test-Path -LiteralPath $UwDll)) {
        New-Item -ItemType Directory -Force $UwDir | Out-Null
        $tmp = "$UwDll.download"
        try {
            Invoke-WebRequest -Uri $UwUrl -OutFile $tmp -UseBasicParsing -TimeoutSec 30
            if ((Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash -ne $UwSha) { throw 'hash mismatch' }
            Move-Item -LiteralPath $tmp -Destination $UwDll -Force
        } catch {
            Remove-Item -LiteralPath $tmp -ErrorAction SilentlyContinue
            Write-Warning "Resolution mod not set up ($($_.Exception.Message)); the game runs at its own size."
            return $false
        }
    }
    # Its options: the size, never its own guess; everything else (FOV, HUD size) stays as the player set it.
    $w, $h = $size -split 'x'
    $ini = Join-Path $UwDir 'uw-options.ini'
    $text = if (Test-Path -LiteralPath $ini) { [IO.File]::ReadAllText($ini) } else { '' }
    foreach ($kv in @(@('auto_res', 'false'), @('res_x', $w), @('res_y', $h))) {
        $pattern = "(?m)^[ \t]*$($kv[0])[ \t]*=.*$"
        if ($text -match $pattern) { $text = [regex]::Replace($text, $pattern, "$($kv[0]) = $($kv[1])") }
        else { $text += "`r`n$($kv[0]) = $($kv[1])`r`n" }
    }
    [IO.File]::WriteAllText($ini, $text)
    $true
}

function Start-Game($s, $hw) {
    if (-not (Test-Ready $s)) { return }
    if (-not $NoGui) { Copy-OldSaves }
    $tier = Get-Tier $hw $s
    if ($tier.Env.Contains('VICTORY_ULTRAWIDE_DLL') -and -not (Get-ResolutionMod $tier.Env.VICTORY_DISPLAY_MODE)) {
        $tier = Get-Tier $hw $s $true
    }
    Set-GameEnv $s $tier
    # Translate every shader and compile every pipeline earlier runs met before the game starts, so play
    # does not stutter on them. Both skip what is done (~1 s when nothing changed); after an update or a
    # driver change it takes minutes. Closing its window skips the rest; the game starts either way.
    # (A brand-new install has no pipelines recorded: the first session records them, later launches compile.)
    if ($s.Precompile -ne 'Off') {
        if ($f) { $f.Hide() }
        Start-Process -FilePath (New-PrepCmd $hw $false) -WorkingDirectory $Root -Wait
        if ($f) { $f.Show() }
    }
    New-Item -ItemType Directory -Force "$Root\logs" | Out-Null
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $env:VICTORY_LOG_FILE = "$Root\logs\run-$stamp.log"
    $env:VICTORY_FRAME_TIMES_FILE = "$Root\logs\frames-$stamp.csv"
    @("$($hw.Cpu) | $($hw.Threads) threads | $($hw.RamGB) GB RAM | $($hw.Gpu) $($hw.Gen) $($hw.VramGB) GB", $tier.Summary, "console=$($tier.Console)") +
        (Get-ChildItem env: | Where-Object Name -match '^(VICTORY|MIMALLOC)_' | Sort-Object Name | ForEach-Object { "$($_.Name)=$($_.Value)" }) |
        Set-Content "$Root\logs\settings-$stamp.txt"
    Start-Process -FilePath $Exe -WorkingDirectory $Root -ArgumentList @('run', '--console', $tier.Console, "`"$(Join-Path $s.GameDir $GameExeName)`"", '--execute')
}

# Temp batch file: translate all shaders (shaders.rpf + the game exe), then compile every recorded pipeline.
# Run from $Root; the game folder comes from VICTORY_GAME_DIR (set by Set-GameEnv) and is expanded inside
# quotes, so spaces, &, ^ and % in folder names are safe. Deletes itself when done.
function New-PrepCmd($hw, $pause) {
    $jobs = [math]::Max(2, [int]($hw.Threads * 2 / 3))
    $cmd = Join-Path $env:TEMP "victory-prep-$(Get-Random).cmd"
    $end = if ($pause) { @('echo.', 'echo Done. You can close this window.', 'pause') } else { @() }
    @('@echo off', 'title Preparing shaders (first time after an update: several minutes)',
      'echo Step 1/2: translating shaders (skips what is done)...',
      ".\$ExeRel shaders `"%VICTORY_GAME_DIR%\shaders.rpf`" `"%VICTORY_GAME_DIR%\$GameExeName`"",
      'echo Step 2/2: compiling pipelines (skips what is done)...',
      ".\$ExeRel warm --jobs $jobs") + $end + @('(goto) 2>nul & del "%~f0"') | Set-Content -LiteralPath $cmd -Encoding ASCII
    $cmd
}

function Start-Warm($s, $hw) {
    if (-not (Test-Ready $s)) { return }
    Set-GameEnv $s (Get-Tier $hw $s)
    Start-Process -FilePath (New-PrepCmd $hw $true) -WorkingDirectory $Root
}

function Reset-Shaders {
    if (Get-Process victory -ErrorAction SilentlyContinue) { Show-Msg 'Close the game first, then use Fix Shaders.' 'OK' 'Warning' | Out-Null; return }
    if (-not (Test-Path -LiteralPath $CacheDir)) { Show-Msg 'There is no shader cache to reset. Run Warm Shaders to build one.' | Out-Null; return }
    $old = "$CacheDir-old-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
    Move-Item -LiteralPath $CacheDir $old
    # Keep only the newest moved-aside cache (names sort by time).
    Get-ChildItem -LiteralPath (Split-Path $CacheDir) -Directory -Filter 'cache-old-*' | Sort-Object Name -Descending | Select-Object -Skip 1 | Remove-Item -Recurse -Force
    Show-Msg "Shader cache moved to $(Split-Path $old -Leaf). Run Warm Shaders next." | Out-Null
}

function Import-Save {
    $d = New-Object Windows.Forms.OpenFileDialog -Property @{ Filter = 'Save (zip)|*.zip'; Title = 'Pick a save zip (SARCxxxx~...zip)' }
    if ($d.ShowDialog() -ne 'OK') { return }
    $slot = Join-Path $DataDir "$TitleId\saves\0009000000000001\00000000-0000-0000-0000-0000$($TitleId.ToLower())"
    $tmp = Join-Path $env:TEMP "victory-save-$(Get-Random)"
    try {
        Expand-Archive -LiteralPath $d.FileName -DestinationPath $tmp
        $dirs = @(Get-ChildItem -LiteralPath $tmp -Directory -Recurse | Where-Object Name -match '^(SARC\d+|Player)~')
        if (-not $dirs.Count) { Show-Msg 'No save slots found in that zip (expected SARC...~ or Player~ folders). Nothing was imported.' 'OK' 'Error' | Out-Null; return }
        # Replace the whole save, never merge: leftover SARC folders (or .bak copies) beside the imported
        # ones make the game reject the slot. The previous save goes to $DataDir\save-backup-<time>, outside
        # the folders the game reads; so does its storage folder when the zip brings one.
        $backup = Join-Path $DataDir "save-backup-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
        if (Test-Path -LiteralPath $slot) { New-Item -ItemType Directory -Force $backup | Out-Null; Move-Item -LiteralPath $slot (Join-Path $backup 'slot') }
        New-Item -ItemType Directory -Force $slot | Out-Null
        foreach ($x in $dirs) { Copy-Item -LiteralPath $x.FullName (Join-Path $slot $x.Name) -Recurse }
        $storage = @(Get-ChildItem -LiteralPath $tmp -Directory -Recurse | Where-Object Name -eq 'storage') | Select-Object -First 1
        if ($storage) {
            $to = Join-Path $DataDir "$TitleId\storage"
            if (Test-Path -LiteralPath $to) { New-Item -ItemType Directory -Force $backup | Out-Null; Move-Item -LiteralPath $to (Join-Path $backup 'storage') }
            Copy-Item -LiteralPath $storage.FullName $to -Recurse
        }
        $kept = if (Test-Path -LiteralPath $backup) { "`nThe previous save was moved to $backup." } else { '' }
        Show-Msg "Imported $($dirs.Count) save folder(s)$(if ($storage) { ' and storage' }).$kept" | Out-Null
    } catch { Show-Msg "Import failed: $($_.Exception.Message)" 'OK' 'Error' | Out-Null }
    finally { if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue } }
}

# Tags like v2026.11.28 or v1.2.3(-beta) -> [version]; anything else -> $null.
function ConvertTo-Version($tag) { if ("$tag" -match '^v?(\d+(\.\d+){1,3})') { [version]$Matches[1] } }

function Check-Update {
    try { $r = Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest" -Headers @{ 'User-Agent' = 'victory-launcher' } -TimeoutSec 10 }
    catch {
        $code = try { [int]$_.Exception.Response.StatusCode } catch { 0 }
        if ($code -eq 404) { Show-Msg 'No releases published yet.' | Out-Null } else { Show-Msg "Could not check for updates: $($_.Exception.Message)" 'OK' 'Warning' | Out-Null }
        return
    }
    $tag = $r.tag_name
    if (-not $tag) { Show-Msg 'No releases published yet.' | Out-Null; return }
    $latest = ConvertTo-Version $tag; $mine = ConvertTo-Version $Version
    if (-not $Version) {
        if ((Show-Msg "Latest release is $tag. Your version is unknown (no version.txt). Open the download page?" 'YesNo' 'Question') -eq 'Yes') { Start-Process $r.html_url }
    } elseif ($latest -and $mine) {
        if ($latest -gt $mine) {
            if ((Show-Msg "New version $tag (you have $Version). Open the download page?" 'YesNo' 'Question') -eq 'Yes') { Start-Process $r.html_url }
        } else { Show-Msg "You have the latest version ($Version)." | Out-Null }
    } elseif ($tag -eq $Version) { Show-Msg "You have the latest version ($Version)." | Out-Null }
    else { Show-Msg "Latest release is $tag, you have $Version (these versions cannot be compared)." | Out-Null }
}

# ---------- window ----------
# The .cmd starts PowerShell hidden, so any startup error is shown in a message box.
try {
$hw = Get-Hardware
$s = Load-Settings
if ($NoGui) { Start-Game $s $hw; exit }
if ($Warm) {
    if (-not (Test-Ready $s)) { exit 1 }
    Set-GameEnv $s (Get-Tier $hw $s); $p = Start-Process -FilePath (New-PrepCmd $hw $false) -WorkingDirectory $Root -NoNewWindow -Wait -PassThru; exit $p.ExitCode
}

$help = @{
    Console     = "Series S (Auto picks it): recommended. Steadier fps, less memory, vehicle damage and physics look right.`nSeries X: fuller detail, but heavier (often ~20 fps), uses more video memory, and damaged cars can show stretched panels.`nSwitch back to Series S if anything looks wrong."
    Resolution  = "Auto: the profile's own size: Series S 1080p (PC FSR from 720p), Series X 4K (PC FSR to 4K).`nAnother size: the game renders and lays out its HUD for it (the free VI-Ultrawide mod, downloaded once). On Series X the PC FSR and frame generation upscale to it; on Series S the game's own upscaler runs (its FSR only knows 1080p)."
    Upscaler    = "FSR 4 / FSR 3: the PC upscaler (sharper, needed for frame generation).`nFSR 4 runs on RX 9000, and on RX 7000 / RX 6000 with a 2026 AMD driver (slower there than FSR 3; falls back to FSR 3 if the driver does not offer it). Auto picks FSR 4 on RX 6000 and newer (FSR 3 where the driver has no FSR 4).`nOff: the game's own built-in upscaler runs instead. It can ghost (trails behind moving things)."
    UpscaleQuality = "Series X only (its PC FSR to 4K). On Series S the game itself renders 720p for 1080p, which the overlay shows as FSR4 QUALITY whatever is picked here."
    FrameGen    = "Needs the Upscaler on. Doubles the frames you see, not the game speed.`nBelow about 25 real fps it smears moving objects."
    Performance = "Uses less video memory and RAM: textures at most 512 px, smaller spare buffers.`n`nOn Series X it also turns OFF FSR and frame generation (the PC FSR there only runs as FSR to 4K, which needs the memory). Upscaler, Upscale quality and Frame generation then do nothing.`n`nLeave it off on 16 GB cards and PCs with 32 GB of RAM."
    Ultrawide   = "Off by default (the mod can break the pause map). On: on a monitor wider than 16:9 (21:9, 32:9) the game runs at the monitor's size with the right FOV and HUD (the free VI-Ultrawide mod, downloaded once).`nWith FSR and frame generation there: Series X profile. On Series S the game's own upscaler runs.`nOff: the profile's own size, shown with bars."
    Detail      = "How far the game keeps full detail and how small a far object can be before it is left out.`nReduced / Low: fewer objects to draw, so more fps where it is busy (each object costs the CPU). Far scenery looks simpler.`nStock: as the console."
    Precompile  = "Before every start, compiles the shaders earlier sessions met, so play does not stutter.`nAbout a second when nothing changed; several minutes after an update or a driver update."
    ShadowRes   = "Size of the sun's shadow maps. Lower: softer, blockier shadows, less GPU work and memory.`nStock: as the console (Series S picks its own)."
    Cascades    = "How many shadow layers the game draws (stock 4). Each layer draws the scene's objects again, which costs the CPU here.`nFewer: more fps where the CPU is the limit; far shadows pop in closer."
    ShadowDist  = "Short: shadows only near the camera (also shrinks every shadow layer). Saves CPU and GPU; far buildings and trees lose their shadows."
    SmallShadows = "Off: no shadows from grass, smoke, particles and see-through objects. Cheap to lose, saves draws."
    Volumetric  = "Fog, light shafts and reflection maps. Low: smaller maps (less GPU and memory)."
    Trees       = "Tree detail tier. Lower: simpler trees, fewer to draw."
    Tessellation = "Low: flatter ground/road relief and no tree tessellation. Less GPU work."
    Foliage     = "Low: plants and secondary trees fade out closer."
    WorldDist   = "How far buildings and objects keep their detailed version (all 3 distance levels). 75 % / 50 %: fewer detailed objects to draw (CPU), far city simpler."
    VehicleDetail = "Cars switch to simpler models closer to the camera. Reduced / Low: fewer details on traffic, less to draw."
    StreamPool  = "Memory the game keeps for streamed textures and models (stock about 3.9 GB, Series S).`nLower: less RAM and video memory used (this PC ran out of both), but things may stream in later or blurrier."
    TextureMax  = "Largest texture size kept on the card. Auto: picked from Quality. The Advanced switches line still wins if it sets VICTORY_TEXTURE_MAX."
    MouseSens   = "Mouse-look speed (keyboard and mouse mode). Default 2.0."
}

# ---------- window (WPF) ----------
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase
[xml]$xaml = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="VIctory" Width="1100" Height="720" WindowStartupLocation="CenterScreen"
        WindowStyle="None" AllowsTransparency="True" Background="Transparent" ResizeMode="CanMinimize"
        FontFamily="Segoe UI" TextOptions.TextFormattingMode="Display" UseLayoutRounding="True">
  <Window.Resources>
    <SolidColorBrush x:Key="Accent" Color="#ED1C24"/>
    <SolidColorBrush x:Key="Fg" Color="#E8E8EC"/>
    <SolidColorBrush x:Key="Muted" Color="#8C8C96"/>
    <SolidColorBrush x:Key="Field" Color="#1B1B20"/>
    <SolidColorBrush x:Key="Line" Color="#2C2C33"/>
    <Style TargetType="ToolTip">
      <Setter Property="Background" Value="#1B1B20"/><Setter Property="Foreground" Value="#E8E8EC"/>
      <Setter Property="BorderBrush" Value="#3A3A42"/><Setter Property="Padding" Value="10,8"/><Setter Property="MaxWidth" Value="420"/>
      <Setter Property="ContentTemplate"><Setter.Value><DataTemplate><TextBlock Text="{Binding}" TextWrapping="Wrap"/></DataTemplate></Setter.Value></Setter>
    </Style>
    <Style TargetType="ScrollBar">
      <Setter Property="Width" Value="8"/><Setter Property="MinWidth" Value="8"/><Setter Property="Background" Value="Transparent"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="ScrollBar">
          <Track x:Name="PART_Track" IsDirectionReversed="True">
            <Track.Thumb><Thumb><Thumb.Template><ControlTemplate TargetType="Thumb">
              <Border x:Name="T" Background="#34343C" CornerRadius="4" Margin="1,0"/>
              <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="T" Property="Background" Value="#55555F"/></Trigger></ControlTemplate.Triggers>
            </ControlTemplate></Thumb.Template></Thumb></Track.Thumb>
          </Track>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style TargetType="ComboBoxItem">
      <Setter Property="Foreground" Value="#E8E8EC"/><Setter Property="Padding" Value="10,7"/><Setter Property="Cursor" Value="Hand"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="ComboBoxItem">
          <Border x:Name="B" Background="Transparent" Padding="{TemplateBinding Padding}" CornerRadius="6"><ContentPresenter/></Border>
          <ControlTemplate.Triggers>
            <Trigger Property="IsSelected" Value="True"><Setter TargetName="B" Property="Background" Value="#3A1518"/></Trigger>
            <Trigger Property="IsHighlighted" Value="True"><Setter TargetName="B" Property="Background" Value="#2C2C34"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style TargetType="ComboBox">
      <Setter Property="Foreground" Value="#E8E8EC"/><Setter Property="Height" Value="36"/><Setter Property="Width" Value="260"/>
      <Setter Property="FontSize" Value="13"/><Setter Property="Cursor" Value="Hand"/><Setter Property="VerticalAlignment" Value="Center"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="ComboBox">
          <Grid>
            <ToggleButton Focusable="False" ClickMode="Press" IsChecked="{Binding IsDropDownOpen, Mode=TwoWay, RelativeSource={RelativeSource TemplatedParent}}">
              <ToggleButton.Template>
                <ControlTemplate TargetType="ToggleButton">
                  <Border x:Name="Bd" Background="#1B1B20" BorderBrush="#2C2C33" BorderThickness="1" CornerRadius="8">
                    <Path HorizontalAlignment="Right" VerticalAlignment="Center" Margin="0,0,14,0" Data="M0,0 L5,5 L10,0" Stroke="#8C8C96" StrokeThickness="1.6"/>
                  </Border>
                  <ControlTemplate.Triggers>
                    <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Bd" Property="BorderBrush" Value="#ED1C24"/></Trigger>
                    <Trigger Property="IsChecked" Value="True"><Setter TargetName="Bd" Property="BorderBrush" Value="#ED1C24"/></Trigger>
                  </ControlTemplate.Triggers>
                </ControlTemplate>
              </ToggleButton.Template>
            </ToggleButton>
            <ContentPresenter IsHitTestVisible="False" Margin="14,0,34,0" VerticalAlignment="Center" Content="{TemplateBinding SelectionBoxItem}"/>
            <Popup IsOpen="{TemplateBinding IsDropDownOpen}" Placement="Bottom" AllowsTransparency="True" Focusable="False" PopupAnimation="Fade">
              <Border Background="#1B1B20" BorderBrush="#3A3A42" BorderThickness="1" CornerRadius="8" Margin="0,4,0,0" Padding="4"
                      MinWidth="{Binding ActualWidth, RelativeSource={RelativeSource TemplatedParent}}">
                <ScrollViewer MaxHeight="320" VerticalScrollBarVisibility="Auto"><ItemsPresenter/></ScrollViewer>
              </Border>
            </Popup>
          </Grid>
          <ControlTemplate.Triggers>
            <Trigger Property="IsEnabled" Value="False"><Setter Property="Opacity" Value="0.35"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style TargetType="TextBox">
      <Setter Property="Foreground" Value="#E8E8EC"/><Setter Property="Background" Value="#1B1B20"/><Setter Property="BorderBrush" Value="#2C2C33"/>
      <Setter Property="CaretBrush" Value="#E8E8EC"/><Setter Property="Height" Value="36"/><Setter Property="Padding" Value="10,0"/>
      <Setter Property="VerticalContentAlignment" Value="Center"/><Setter Property="FontSize" Value="13"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="TextBox">
          <Border x:Name="Bd" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}" BorderThickness="1" CornerRadius="8">
            <ScrollViewer x:Name="PART_ContentHost" Margin="{TemplateBinding Padding}" VerticalAlignment="Center"/>
          </Border>
          <ControlTemplate.Triggers>
            <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="Bd" Property="BorderBrush" Value="#ED1C24"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style x:Key="Nav" TargetType="RadioButton">
      <Setter Property="Foreground" Value="#9A9AA4"/><Setter Property="FontSize" Value="14"/><Setter Property="Margin" Value="0,2"/><Setter Property="Cursor" Value="Hand"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="RadioButton">
          <Border x:Name="B" CornerRadius="9" Padding="16,11" Background="Transparent">
            <Grid>
              <Border x:Name="Bar" Width="3" HorizontalAlignment="Left" Margin="-16,2,0,2" Background="#ED1C24" CornerRadius="2" Visibility="Collapsed"/>
              <ContentPresenter VerticalAlignment="Center"/>
            </Grid>
          </Border>
          <ControlTemplate.Triggers>
            <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="B" Property="Background" Value="#17171B"/><Setter Property="Foreground" Value="#E8E8EC"/></Trigger>
            <Trigger Property="IsChecked" Value="True"><Setter TargetName="B" Property="Background" Value="#1E1E24"/><Setter Property="Foreground" Value="White"/><Setter TargetName="Bar" Property="Visibility" Value="Visible"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style x:Key="Tool" TargetType="Button">
      <Setter Property="Foreground" Value="#A8A8B2"/><Setter Property="FontSize" Value="12.5"/><Setter Property="Cursor" Value="Hand"/><Setter Property="Margin" Value="0,1"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="Button">
          <Border x:Name="B" CornerRadius="7" Padding="16,7" Background="Transparent"><ContentPresenter HorizontalAlignment="Left"/></Border>
          <ControlTemplate.Triggers>
            <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="B" Property="Background" Value="#17171B"/><Setter Property="Foreground" Value="White"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style x:Key="Ghost" TargetType="Button">
      <Setter Property="Foreground" Value="#E8E8EC"/><Setter Property="FontSize" Value="12.5"/><Setter Property="Cursor" Value="Hand"/><Setter Property="Height" Value="36"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="Button">
          <Border x:Name="B" CornerRadius="8" Padding="14,0" Background="#1B1B20" BorderBrush="#2C2C33" BorderThickness="1">
            <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
          </Border>
          <ControlTemplate.Triggers>
            <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="B" Property="BorderBrush" Value="#ED1C24"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style x:Key="Chrome" TargetType="Button">
      <Setter Property="Foreground" Value="#8C8C96"/><Setter Property="Width" Value="40"/><Setter Property="Height" Value="32"/><Setter Property="FontSize" Value="13"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="Button">
          <Border x:Name="B" CornerRadius="7" Background="Transparent"><ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/></Border>
          <ControlTemplate.Triggers>
            <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="B" Property="Background" Value="#26262C"/><Setter Property="Foreground" Value="White"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
    <Style x:Key="Play" TargetType="Button">
      <Setter Property="Foreground" Value="White"/><Setter Property="FontSize" Value="17"/><Setter Property="FontWeight" Value="SemiBold"/>
      <Setter Property="Cursor" Value="Hand"/><Setter Property="Width" Value="230"/><Setter Property="Height" Value="54"/>
      <Setter Property="Template"><Setter.Value>
        <ControlTemplate TargetType="Button">
          <Border x:Name="B" CornerRadius="12">
            <Border.Background><LinearGradientBrush StartPoint="0,0" EndPoint="1,1"><GradientStop Color="#FF3B42" Offset="0"/><GradientStop Color="#C4121A" Offset="1"/></LinearGradientBrush></Border.Background>
            <Border.Effect><DropShadowEffect Color="#ED1C24" BlurRadius="22" ShadowDepth="0" Opacity="0.45"/></Border.Effect>
            <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
          </Border>
          <ControlTemplate.Triggers>
            <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="B" Property="Opacity" Value="0.9"/></Trigger>
            <Trigger Property="IsPressed" Value="True"><Setter TargetName="B" Property="Opacity" Value="0.75"/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>
      </Setter.Value></Setter>
    </Style>
  </Window.Resources>

  <Border CornerRadius="16" Background="#111114" BorderBrush="#26262C" BorderThickness="1">
    <Grid>
      <Grid.ColumnDefinitions><ColumnDefinition Width="250"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>

      <!-- sidebar -->
      <Border Grid.Column="0" Background="#0B0B0D" CornerRadius="16,0,0,16">
        <DockPanel Margin="18,22,18,18">
          <StackPanel DockPanel.Dock="Top">
            <Image x:Name="Logo" MaxHeight="120" Stretch="Uniform" HorizontalAlignment="Left" Margin="4,0,0,10" Visibility="Collapsed"/>
            <TextBlock Text="VIctory" FontSize="34" FontWeight="Bold" Margin="4,0,0,0">
              <TextBlock.Foreground><LinearGradientBrush StartPoint="0,0" EndPoint="1,0"><GradientStop Color="#FF4A50" Offset="0"/><GradientStop Color="#D0121A" Offset="1"/></LinearGradientBrush></TextBlock.Foreground>
            </TextBlock>
            <TextBlock x:Name="VersionText" Foreground="{StaticResource Muted}" FontSize="12" Margin="6,0,0,18"/>
            <Border Background="#141418" CornerRadius="12" Padding="14,12" Margin="0,0,0,22" BorderBrush="#202026" BorderThickness="1">
              <StackPanel>
                <TextBlock Text="THIS PC" Foreground="#ED1C24" FontSize="10.5" FontWeight="SemiBold" Margin="0,0,0,6"/>
                <TextBlock x:Name="HwGpu" Foreground="{StaticResource Fg}" FontSize="12.5" TextWrapping="Wrap"/>
                <TextBlock x:Name="HwCpu" Foreground="{StaticResource Muted}" FontSize="12" TextWrapping="Wrap" Margin="0,4,0,0"/>
                <TextBlock x:Name="HwWarn" Foreground="#F0B030" FontSize="11.5" TextWrapping="Wrap" Margin="0,6,0,0" Visibility="Collapsed"/>
              </StackPanel>
            </Border>
            <RadioButton x:Name="NavGame" Style="{StaticResource Nav}" GroupName="nav" Content="Game" IsChecked="True"/>
            <RadioButton x:Name="NavDisplay" Style="{StaticResource Nav}" GroupName="nav" Content="Display and upscaling"/>
            <RadioButton x:Name="NavEngine" Style="{StaticResource Nav}" GroupName="nav" Content="Engine graphics"/>
            <RadioButton x:Name="NavAdvanced" Style="{StaticResource Nav}" GroupName="nav" Content="Advanced"/>
          </StackPanel>
          <StackPanel DockPanel.Dock="Bottom" VerticalAlignment="Bottom">
            <TextBlock Text="TOOLS" Foreground="#5E5E68" FontSize="10.5" FontWeight="SemiBold" Margin="16,0,0,6"/>
            <Button x:Name="BtnWarm" Style="{StaticResource Tool}" Content="Warm shaders"/>
            <Button x:Name="BtnFix" Style="{StaticResource Tool}" Content="Fix shaders"/>
            <Button x:Name="BtnSave" Style="{StaticResource Tool}" Content="Import save"/>
            <Button x:Name="BtnLogs" Style="{StaticResource Tool}" Content="Open logs"/>
            <Button x:Name="BtnUpdates" Style="{StaticResource Tool}" Content="Check for updates"/>
          </StackPanel>
        </DockPanel>
      </Border>

      <!-- main -->
      <Grid Grid.Column="1">
        <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
        <Grid x:Name="TitleBar" Grid.Row="0" Background="Transparent" Height="44">
          <StackPanel Orientation="Horizontal" HorizontalAlignment="Right" Margin="0,8,10,0">
            <Button x:Name="BtnMin" Style="{StaticResource Chrome}" Content="&#x2014;"/>
            <Button x:Name="BtnClose" Style="{StaticResource Chrome}" Content="&#x2715;"/>
          </StackPanel>
        </Grid>
        <StackPanel Grid.Row="1" Margin="36,0,36,14">
          <TextBlock x:Name="PageTitle" Foreground="White" FontSize="26" FontWeight="SemiBold"/>
          <TextBlock x:Name="PageSub" Foreground="{StaticResource Muted}" FontSize="13" Margin="0,4,0,0"/>
        </StackPanel>
        <ScrollViewer Grid.Row="2" VerticalScrollBarVisibility="Auto" Padding="36,0,30,10">
          <Grid x:Name="Pages"/>
        </ScrollViewer>
        <Border Grid.Row="3" Background="#0E0E11" CornerRadius="0,0,16,0" BorderBrush="#1F1F25" BorderThickness="0,1,0,0" Padding="36,16">
          <Grid>
            <Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
            <StackPanel VerticalAlignment="Center">
              <TextBlock Text="WHAT WILL RUN" Foreground="#5E5E68" FontSize="10.5" FontWeight="SemiBold"/>
              <TextBlock x:Name="Summary" Foreground="{StaticResource Fg}" FontSize="13.5" TextWrapping="Wrap" Margin="0,4,20,0"/>
            </StackPanel>
            <Button x:Name="BtnPlay" Grid.Column="1" Style="{StaticResource Play}" Content="PLAY"/>
          </Grid>
        </Border>
      </Grid>
    </Grid>
  </Border>
</Window>
'@
$f = [Windows.Markup.XamlReader]::Load((New-Object System.Xml.XmlNodeReader $xaml))
function UI($name) { $f.FindName($name) }
$brush = { param($hex) [Windows.Media.BrushConverter]::new().ConvertFromString($hex) }

# Optional picture of your own beside the launcher (logo.png); not shipped.
$logo = Join-Path $Root 'logo.png'
if (Test-Path -LiteralPath $logo) {
    $bmp = New-Object System.Windows.Media.Imaging.BitmapImage
    $bmp.BeginInit(); $bmp.CacheOption = 'OnLoad'; $bmp.UriSource = [Uri]$logo; $bmp.EndInit()
    (UI 'Logo').Source = $bmp; (UI 'Logo').Visibility = 'Visible'
}
(UI 'VersionText').Text =if ($Version) { "version $Version" } else { 'launcher' }
(UI 'HwGpu').Text = "$($hw.Gpu)`n$($hw.Gen), $(if ($hw.VramGB) { "$($hw.VramGB) GB" } else { 'VRAM ?' })"
(UI 'HwCpu').Text = "$($hw.Cpu)`n$($hw.Threads) threads, $($hw.RamGB) GB RAM"
if ($hw.Warning) { (UI 'HwWarn').Text = $hw.Warning; (UI 'HwWarn').Visibility = 'Visible' }

$boxes = @{}
$pages = @{}
$titles = @{
    Game     = @('Game', 'Quality, console profile, frame rate and controls.')
    Display  = @('Display and upscaling', 'Resolution, window, FSR and frame generation.')
    Engine   = @('Engine graphics', "The title's own settings, patched at start. Stock = as the console; each change is checked byte for byte.")
    Advanced = @('Advanced', 'Game folder, shader compilation and raw switches.')
}
foreach ($k in $titles.Keys) {
    $p = New-Object Windows.Controls.StackPanel -Property @{ Visibility = 'Collapsed' }
    [void](UI 'Pages').Children.Add($p); $pages[$k] = $p
}
$card = $null
function New-Card($page, $heading) {
    $b = New-Object Windows.Controls.Border -Property @{ Background = (& $brush '#16161A'); CornerRadius = 14; Padding = '22,10,22,10'; Margin = '0,0,0,16'; BorderBrush = (& $brush '#202026'); BorderThickness = 1 }
    $st = New-Object Windows.Controls.StackPanel
    $h = New-Object Windows.Controls.TextBlock -Property @{ Text = $heading.ToUpper(); Foreground = (& $brush '#ED1C24'); FontSize = 11; FontWeight = 'SemiBold'; Margin = '0,8,0,4' }
    [void]$st.Children.Add($h); $b.Child = $st; [void]$pages[$page].Children.Add($b)
    $script:card = $st
}
function Add-Row($label, $key, $items) {
    $g = New-Object Windows.Controls.Grid -Property @{ Margin = '0,8,0,8' }
    $c1 = New-Object Windows.Controls.ColumnDefinition; $c1.Width = New-Object Windows.GridLength(1, 'Star')
    $c2 = New-Object Windows.Controls.ColumnDefinition; $c2.Width = [Windows.GridLength]::Auto
    $g.ColumnDefinitions.Add($c1); $g.ColumnDefinitions.Add($c2)
    $left = New-Object Windows.Controls.StackPanel -Property @{ VerticalAlignment = 'Center'; Margin = '0,0,24,0' }
    [void]$left.Children.Add((New-Object Windows.Controls.TextBlock -Property @{ Text = $label; Foreground = (& $brush '#E8E8EC'); FontSize = 14 }))
    if ($help[$key]) {
        $line = ($help[$key] -split "`n")[0]
        [void]$left.Children.Add((New-Object Windows.Controls.TextBlock -Property @{ Text = $line; Foreground = (& $brush '#7E7E88'); FontSize = 12; TextWrapping = 'Wrap'; Margin = '0,2,0,0'; TextTrimming = 'CharacterEllipsis'; MaxHeight = 34 }))
        $g.ToolTip = $help[$key]
    }
    $c = New-Object Windows.Controls.ComboBox
    foreach ($i in $items) { [void]$c.Items.Add($i) }
    $c.SelectedItem = $s[$key]
    if ($c.SelectedIndex -lt 0) {
        $base = "$($s[$key])" -replace ' \(.*$', ''
        $same = @($items | Where-Object { ($_ -replace ' \(.*$', '') -eq $base })
        if ($same) { $c.SelectedItem = $same[0] } else { $c.SelectedIndex = 0 }
    }
    [Windows.Controls.Grid]::SetColumn($c, 1)
    [void]$g.Children.Add($left); [void]$g.Children.Add($c)
    if ($script:card.Children.Count -gt 1) {
        [void]$script:card.Children.Add((New-Object Windows.Controls.Border -Property @{ Height = 1; Background = (& $brush '#202026') }))
    }
    [void]$script:card.Children.Add($g)
    $script:boxes[$key] = $c
}
$help.SkipIntro = 'Fast-forwards the startup videos. In-game cutscenes are unaffected.'

# --- Game
New-Card 'Game' 'Preset'
Add-Row 'Quality' 'Quality' @('Auto', 'High', 'Medium', 'Low')
Add-Row 'Console profile' 'Console' @('Auto', 'Series S', 'Series X (heavier)')
if ($s.Console -like 'Series X*') { $boxes.Console.SelectedItem = 'Series X (heavier)' }
Add-Row 'Performance mode' 'Performance' @('Off', 'On')
New-Card 'Game' 'Frame rate'
Add-Row 'Frame rate' 'FrameRate' @('Locked 30', 'Uncapped (unstable)')
New-Card 'Game' 'Controls and startup'
Add-Row 'Mouse and keyboard' 'Mouse' @('On', 'Off')
Add-Row 'Mouse sensitivity' 'MouseSens' @('Default', '1.0', '1.5', '3.0', '4.0')
Add-Row 'Skip intro movie' 'SkipIntro' @('On', 'Off')

# --- Display
New-Card 'Display' 'Screen'
Add-Row 'Resolution' 'Resolution' @('Auto', '1080p', '1440p', '4K')
Add-Row 'Window' 'Window' @('Borderless', 'Windowed')
Add-Row 'Ultrawide' 'Ultrawide' @('Off', 'On')
Add-Row 'Performance overlay (F3)' 'Overlay' @('Off', 'On')
New-Card 'Display' 'Upscaling'
if ($s.Upscaler -like 'FSR 4*') { $s.Upscaler = 'FSR 4' }
Add-Row 'Upscaler' 'Upscaler' @('Auto', 'FSR 4', 'FSR 3', 'Off')
Add-Row 'Upscale quality' 'UpscaleQuality' @('Performance', 'Balanced', 'Quality')
Add-Row 'Frame generation' 'FrameGen' @('Off', 'Auto (newest for this card)', 'FSR 3 FG', 'FSR 4 FG')
Add-Row 'Ray tracing' 'RayTracing' @('Off', 'Software')

# --- Engine graphics
New-Card 'Engine' 'Shadows'
Add-Row 'Shadow resolution' 'ShadowRes' @('Stock', '2048 (high)', '1536 (medium)', '1280 (low)', '1024 (lowest)')
Add-Row 'Shadow cascades' 'Cascades' @('Stock (4)', '3', '2 (more fps)', '1 (most fps)')
Add-Row 'Shadow distance' 'ShadowDist' @('Stock', 'Short (more fps)')
Add-Row 'Small shadows' 'SmallShadows' @('Stock', 'Off')
New-Card 'Engine' 'World and detail'
Add-Row 'Detail distance' 'Detail' @('Stock', 'Reduced (more fps)', 'Low (most fps)')
Add-Row 'World distance' 'WorldDist' @('Stock', '75 %', '50 % (most fps)')
Add-Row 'Vehicle detail' 'VehicleDetail' @('Stock', 'Reduced', 'Low')
Add-Row 'Trees' 'Trees' @('Stock', 'Low', 'Med', 'High', 'Ultra')
Add-Row 'Foliage' 'Foliage' @('Stock', 'Low')
Add-Row 'Tessellation' 'Tessellation' @('Stock', 'Low')
Add-Row 'Volumetrics' 'Volumetric' @('Stock', 'Low', 'Med', 'High', 'Ultra')
New-Card 'Engine' 'Memory'
Add-Row 'Texture size max' 'TextureMax' @('Auto', '512', '1024', '2048')
Add-Row 'Streaming pool' 'StreamPool' @('Stock', '3072 MB', '2048 MB (least memory)')
$engineKeys = 'ShadowRes', 'Cascades', 'ShadowDist', 'SmallShadows', 'Detail', 'WorldDist', 'VehicleDetail', 'Trees', 'Foliage', 'Tessellation', 'Volumetric', 'TextureMax', 'StreamPool'
$reset = New-Object Windows.Controls.Button -Property @{ Content = 'Reset engine graphics to Stock'; Style = $f.FindResource('Ghost'); HorizontalAlignment = 'Left'; Margin = '0,0,0,16' }
$reset.Add_Click({ foreach ($k in $engineKeys) { $boxes[$k].SelectedIndex = 0 } })
[void]$pages.Engine.Children.Add($reset)

# --- Advanced
New-Card 'Advanced' 'Shaders'
Add-Row 'Compile shaders first' 'Precompile' @('On', 'Off')
New-Card 'Advanced' 'Game folder'
$gdock = New-Object Windows.Controls.DockPanel -Property @{ Margin = '0,8,0,10' }
$gb = New-Object Windows.Controls.Button -Property @{ Content = 'Browse'; Style = $f.FindResource('Ghost'); Margin = '10,0,0,0'; Width = 96 }
[Windows.Controls.DockPanel]::SetDock($gb, 'Right')
$gt = New-Object Windows.Controls.TextBox -Property @{ Text = $s.GameDir }
[void]$gdock.Children.Add($gb); [void]$gdock.Children.Add($gt); [void]$card.Children.Add($gdock)
$gb.Add_Click({ $d = New-Object Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq 'OK') { $gt.Text = $d.SelectedPath } })
New-Card 'Advanced' 'Advanced switches'
[void]$card.Children.Add((New-Object Windows.Controls.TextBlock -Property @{ Text = "KEY=value pairs separated by ';'. They win over everything above."; Foreground = (& $brush '#7E7E88'); FontSize = 12; Margin = '0,2,0,8' }))
$xt = New-Object Windows.Controls.TextBox -Property @{ Text = $s.Extra; Margin = '0,0,0,10' }
[void]$card.Children.Add($xt)

# --- navigation
$nav = @{ NavGame = 'Game'; NavDisplay = 'Display'; NavEngine = 'Engine'; NavAdvanced = 'Advanced' }
function Show-Page($key) {
    foreach ($k in $pages.Keys) { $pages[$k].Visibility = if ($k -eq $key) { 'Visible' } else { 'Collapsed' } }
    (UI 'PageTitle').Text = $titles[$key][0]; (UI 'PageSub').Text = $titles[$key][1]
}
foreach ($n in $nav.Keys) { $page = $nav[$n]; (UI $n).Add_Checked({ Show-Page $page }.GetNewClosure()) }
Show-Page 'Game'

# Read-Form only updates $s; victory.ini is written on Play, Warm shaders and close.
function Read-Form {
    foreach ($k in $boxes.Keys) { $s[$k] = [string]$boxes[$k].SelectedItem }
    $s.GameDir = $gt.Text.Trim(); $s.Extra = $xt.Text.Trim()
}
function Show-Tier {
    Read-Form
    $t = Get-Tier $hw $s
    (UI 'Summary').Text = $t.Summary
    # Upscale quality is the PC FSR's to 4K, Series X only: on Series S the game picks 720p for 1080p itself.
    $boxes.UpscaleQuality.IsEnabled = ($t.Console -eq 'series-x')
}
foreach ($c in $boxes.Values) { $c.Add_SelectionChanged({ Show-Tier }) }

(UI 'TitleBar').Add_MouseLeftButtonDown({ $f.DragMove() })
(UI 'BtnMin').Add_Click({ $f.WindowState = 'Minimized' })
(UI 'BtnClose').Add_Click({ $f.Close() })
(UI 'BtnPlay').Add_Click({ Read-Form; Save-Settings $s; Start-Game $s $hw })
(UI 'BtnWarm').Add_Click({ Read-Form; Save-Settings $s; Start-Warm $s $hw })
(UI 'BtnFix').Add_Click({ Reset-Shaders })
(UI 'BtnSave').Add_Click({ Import-Save })
(UI 'BtnLogs').Add_Click({ New-Item -ItemType Directory -Force "$Root\logs" | Out-Null; Start-Process "$Root\logs" })
(UI 'BtnUpdates').Add_Click({ Check-Update })
$f.Add_Closing({ try { Read-Form; Save-Settings $s } catch { } })
Show-Tier
# Small or scaled screens: never taller than the work area (the settings scroll).
$work = [Windows.SystemParameters]::WorkArea
if ($f.Height -gt $work.Height) { $f.Height = $work.Height }
# An application loop, not ShowDialog: Start-Game hides and shows the window around shader warming,
# and hiding a modal WPF window would end its dialog (and the launcher with it).
$app = New-Object Windows.Application -Property @{ ShutdownMode = 'OnMainWindowClose' }
[void]$app.Run($f)
[Environment]::Exit(0)   # also ends the -NoExit console the .cmd opened
} catch {
    [void][Windows.Forms.MessageBox]::Show("The launcher hit an error:`n`n$($_.Exception.Message)`n`n$($_.InvocationInfo.PositionMessage)", 'VIctory', 'OK', 'Error')
    [Environment]::Exit(1)
}
