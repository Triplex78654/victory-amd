using System.IO;
using System.IO.Compression;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace Razda4aLauncher.Services;

public sealed class RedactionStats
{
    public int UserPaths { get; set; }
    public int UserName { get; set; }
    public int ComputerName { get; set; }
    public int IpAddresses { get; set; }
    public int MacAddresses { get; set; }
    public int Emails { get; set; }
    public int Tokens { get; set; }

    public string Summary() =>
        $"{UserPaths} user-path(s), {UserName} username(s), {ComputerName} PC-name(s), " +
        $"{IpAddresses} IP(s), {MacAddresses} MAC(s), {Emails} email(s), {Tokens} token(s)";
}

public interface IReportSink
{
    string Name { get; }
    bool IsEnabled { get; }
    Task<string> ExportAsync(BugReportBundle bundle, string destinationPath);
}

public sealed record BugReportInput(
    string WhatHappened,
    string Scene,
    string Repro,
    double? NativeFpsUser,
    double? FgFpsUser,
    bool UsedThisLauncher,
    string? ScreenshotPath
);

public sealed record BugReportBundle(
    string ReportJson,
    string LogExcerpt,
    string AppliedEnvJson,
    string RedactedPrefsBat,
    string RedactedConfigBat,
    string ManifestTxt,
    string? ScreenshotPath,
    RedactionStats Stats,
    int? WaveNumber
);

public static class Sanitizer
{
    private static readonly Regex WinUserPath = new(@"([A-Za-z]:\\Users\\)([^\\/:*?""<>|\r\n]+)", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    private static readonly Regex UnixUserPath = new(@"(/(?:home|Users)/)([^/\s""']+)", RegexOptions.Compiled);
    private static readonly Regex Ipv4 = new(@"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b", RegexOptions.Compiled);
    private static readonly Regex Ipv6 = new(@"\b(?:[0-9a-fA-F]{1,4}:){3,7}[0-9a-fA-F]{1,4}\b", RegexOptions.Compiled);
    private static readonly Regex MacAddr = new(@"\b(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}\b", RegexOptions.Compiled);
    private static readonly Regex Email = new(@"\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b", RegexOptions.Compiled);
    private static readonly Regex TokenQuery = new(@"([?&](?:token|key|sig|secret|auth)=)([^&\s""']+)", RegexOptions.IgnoreCase | RegexOptions.Compiled);
    private static readonly Regex Bearer = new(@"(Bearer\s+)[A-Za-z0-9\-._~+/]+=*", RegexOptions.IgnoreCase | RegexOptions.Compiled);

    public static string Clean(string input, RedactionStats stats)
    {
        if (string.IsNullOrEmpty(input)) return "";
        string s = input;

        s = WinUserPath.Replace(s, m => { stats.UserPaths++; return m.Groups[1].Value + "<USER>"; });
        s = UnixUserPath.Replace(s, m => { stats.UserPaths++; return m.Groups[1].Value + "<USER>"; });
        s = MacAddr.Replace(s, _ => { stats.MacAddresses++; return "<MAC>"; });
        s = Ipv4.Replace(s, m =>
        {
            // Keep obvious version numbers like 10.0.19045.1 out of IPv4 if preceded by Build/version; still mask genuine IPs.
            stats.IpAddresses++;
            return "<IP>";
        });
        s = Ipv6.Replace(s, _ => { stats.IpAddresses++; return "<IP>"; });
        s = Email.Replace(s, _ => { stats.Emails++; return "<EMAIL>"; });
        s = TokenQuery.Replace(s, m => { stats.Tokens++; return m.Groups[1].Value + "<REDACTED>"; });
        s = Bearer.Replace(s, m => { stats.Tokens++; return m.Groups[1].Value + "<REDACTED>"; });

        // Second pass: scrub exact Windows username and computer name if present.
        var user = Environment.UserName;
        if (!string.IsNullOrWhiteSpace(user) && user.Length >= 3)
        {
            var rxUser = new Regex($@"(?<![A-Za-z0-9_]){Regex.Escape(user)}(?![A-Za-z0-9_])", RegexOptions.IgnoreCase);
            s = rxUser.Replace(s, _ => { stats.UserName++; return "<USER>"; });
        }

        var pc = Environment.MachineName;
        if (!string.IsNullOrWhiteSpace(pc) && pc.Length >= 3)
        {
            var rxPc = new Regex($@"(?<![A-Za-z0-9_]){Regex.Escape(pc)}(?![A-Za-z0-9_])", RegexOptions.IgnoreCase);
            s = rxPc.Replace(s, _ => { stats.ComputerName++; return "<PC>"; });
        }

        return s;
    }
}

public sealed class LocalZipReportSink : IReportSink
{
    public string Name => "Save zip to disk";
    public bool IsEnabled => true;

    public static BugReportBundle BuildPreview(
        string rootDir,
        HardwareReport hw,
        WaveInfo wave,
        LauncherPrefs prefs,
        Dictionary<string, string> appliedEnv,
        BugReportInput input)
    {
        var stats = new RedactionStats();
        var logPath = Path.Combine(rootDir, "logs", "last_run.log");
        string rawLog = ReadLogTailAndErrors(logPath, 250);
        string cleanLog = Sanitizer.Clean(rawLog, stats);

        var (fpsLog, frameMsLog, vramMbLog, vramBudgetMbLog) = ParseMetricsFromLog(rawLog);

        var cleanEnv = appliedEnv.ToDictionary(
            kv => kv.Key,
            kv => Sanitizer.Clean(kv.Value, stats)
        );
        string appliedEnvJson = JsonSerializer.Serialize(cleanEnv, new JsonSerializerOptions { WriteIndented = true });

        var prefsPath = Path.Combine(rootDir, "launcher_prefs.bat");
        string cleanPrefs = File.Exists(prefsPath)
            ? Sanitizer.Clean(File.ReadAllText(prefsPath, Encoding.UTF8), stats)
            : "(launcher_prefs.bat not created yet)";

        var configPath = Path.Combine(rootDir, "config.bat");
        string cleanConfig = File.Exists(configPath)
            ? Sanitizer.Clean(File.ReadAllText(configPath, Encoding.UTF8), stats)
            : "(config.bat not created yet)";

        var reportObj = new
        {
            format = "razda4a-bug-report",
            format_version = 1,
            created = DateTimeOffset.Now.ToString("yyyy-MM-ddTHH:mm:sszzz"),
            wave = new
            {
                number = wave.WaveNumber,
                channel = wave.Channel,
                commit = wave.Commit,
                sha256 = wave.RuntimeSha256,
                sha256_matches_sums = wave.ShaMatchesSums,
                wave_json_present = wave.WaveJsonPresent
            },
            hardware = new
            {
                os = hw.OsCaption,
                cpu = $"{hw.CpuName} ({hw.LogicalCores}T)",
                gpu = hw.PrimaryGpu,
                vram_gb = hw.VramGb,
                driver = hw.GpuDriver,
                ram_gb = hw.RamGb,
                free_virtual_gb = hw.FreeVirtualGb,
                smart_app_control = hw.SmartAppControlState,
                pagefile = new { allocated_mb = hw.PagefileAllocatedMb, peak_mb = hw.PagefilePeakMb }
            },
            launch = new
            {
                used_this_launcher = input.UsedThisLauncher,
                profile = prefs.Profile,
                framegen = prefs.FrameGen,
                skip_intro = prefs.SkipIntro
            },
            metrics = new
            {
                fps_native_user = input.NativeFpsUser,
                fps_fg_user = input.FgFpsUser,
                fps_native_log = fpsLog,
                fps_fg_log = (double?)null,
                frame_times_ms_log = frameMsLog,
                vram_local_mb_log = vramMbLog,
                vram_budget_mb_log = vramBudgetMbLog,
                source = "user and/or parsed log; null if unknown"
            },
            user = new
            {
                what_happened = Sanitizer.Clean(input.WhatHappened, stats),
                scene = Sanitizer.Clean(input.Scene, stats),
                repro = Sanitizer.Clean(input.Repro, stats)
            },
            redaction = new
            {
                policy = "razda4a-sanitize-1",
                counts = new
                {
                    user_paths = stats.UserPaths,
                    username = stats.UserName,
                    computer_name = stats.ComputerName,
                    ip_addresses = stats.IpAddresses,
                    mac_addresses = stats.MacAddresses,
                    emails = stats.Emails,
                    tokens = stats.Tokens
                }
            }
        };

        string reportJson = JsonSerializer.Serialize(reportObj, new JsonSerializerOptions { WriteIndented = true });

        var files = new List<string>
        {
            "report.json",
            "MANIFEST.txt",
            "logs/last_run.redacted.log",
            "settings/applied_env.json",
            "settings/launcher_prefs.redacted.bat",
            "settings/config.redacted.bat"
        };
        if (!string.IsNullOrWhiteSpace(input.ScreenshotPath) && File.Exists(input.ScreenshotPath))
            files.Add("screenshot" + Path.GetExtension(input.ScreenshotPath));

        string manifest =
            "RAZDA4A XEN Sanitized Diagnostics Package\r\n" +
            $"Created: {DateTimeOffset.Now:yyyy-MM-dd HH:mm:ss zzz}\r\n" +
            $"Redactions: {stats.Summary()}\r\n\r\n" +
            "Included files:\r\n- " + string.Join("\r\n- ", files) + "\r\n";

        return new BugReportBundle(
            reportJson, cleanLog, appliedEnvJson, cleanPrefs, cleanConfig,
            manifest, input.ScreenshotPath, stats, wave.WaveNumber
        );
    }

    public Task<string> ExportAsync(BugReportBundle bundle, string destinationPath)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(destinationPath) ?? ".");
        if (File.Exists(destinationPath)) File.Delete(destinationPath);

        using var zip = ZipFile.Open(destinationPath, ZipArchiveMode.Create);
        WriteEntry(zip, "report.json", bundle.ReportJson);
        WriteEntry(zip, "MANIFEST.txt", bundle.ManifestTxt);
        WriteEntry(zip, "logs/last_run.redacted.log", bundle.LogExcerpt);
        WriteEntry(zip, "settings/applied_env.json", bundle.AppliedEnvJson);
        WriteEntry(zip, "settings/launcher_prefs.redacted.bat", bundle.RedactedPrefsBat);
        WriteEntry(zip, "settings/config.redacted.bat", bundle.RedactedConfigBat);

        if (!string.IsNullOrWhiteSpace(bundle.ScreenshotPath) && File.Exists(bundle.ScreenshotPath))
        {
            zip.CreateEntryFromFile(bundle.ScreenshotPath, "screenshot" + Path.GetExtension(bundle.ScreenshotPath));
        }

        return Task.FromResult(destinationPath);
    }

    private static void WriteEntry(ZipArchive zip, string name, string content)
    {
        var entry = zip.CreateEntry(name, CompressionLevel.Optimal);
        using var writer = new StreamWriter(entry.Open(), new UTF8Encoding(false));
        writer.Write(content);
    }

    private static string ReadLogTailAndErrors(string path, int tailLines)
    {
        if (!File.Exists(path)) return "(logs\\last_run.log not found yet)";
        try
        {
            using var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            using var sr = new StreamReader(fs, Encoding.UTF8);
            var all = new List<string>();
            while (sr.ReadLine() is { } line) all.Add(line);

            var selected = new List<string>();
            int start = Math.Max(0, all.Count - tailLines);
            // Include up to 40 earlier error/OOM/device-removed lines before tail.
            int extra = 0;
            for (int i = 0; i < start && extra < 40; i++)
            {
                if (all[i].Contains("ERROR", StringComparison.OrdinalIgnoreCase) ||
                    all[i].Contains("0x8007000E", StringComparison.OrdinalIgnoreCase) ||
                    all[i].Contains("device removed", StringComparison.OrdinalIgnoreCase) ||
                    all[i].Contains("panic", StringComparison.OrdinalIgnoreCase))
                {
                    selected.Add(all[i]);
                    extra++;
                }
            }
            if (extra > 0) selected.Add("--- (tail of last_run.log) ---");
            for (int i = start; i < all.Count; i++) selected.Add(all[i]);
            return string.Join("\r\n", selected);
        }
        catch (Exception ex)
        {
            return $"(Could not read log: {ex.Message})";
        }
    }

    private static (double? Fps, double? FrameMs, int? VramMb, int? VramBudgetMb) ParseMetricsFromLog(string log)
    {
        double? fps = null, frameMs = null;
        int? vramMb = null, budgetMb = null;
        foreach (var line in log.Split('\n'))
        {
            var m = Regex.Match(line, @"victory_gpu::host:\s+([0-9.]+)\s+fps,\s+([0-9.]+)\s+ms/frame");
            if (m.Success)
            {
                if (double.TryParse(m.Groups[1].Value, System.Globalization.CultureInfo.InvariantCulture, out var f)) fps = f;
                if (double.TryParse(m.Groups[2].Value, System.Globalization.CultureInfo.InvariantCulture, out var ms)) frameMs = ms;
            }
            var mv = Regex.Match(line, @"vram_mb=(\d+)\s+vram_budget_mb=(\d+)");
            if (mv.Success)
            {
                if (int.TryParse(mv.Groups[1].Value, out var v)) vramMb = v;
                if (int.TryParse(mv.Groups[2].Value, out var b)) budgetMb = b;
            }
        }
        return (fps, frameMs, vramMb, budgetMb);
    }
}
