using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Security.Cryptography;
using StringApp;

const string origin = "https://string.example/";
foreach (var (uri, expected) in new[] {
    (origin + "index.html", true), (origin + "index.html#songs", true),
    (origin + "index.html?view=home", true), (origin + "_look/art.svg", false),
    (origin + "_addon/sample/icon.svg", false), (origin + "_media/sample.png", false),
    ("https://example.test/index.html", false), ("http://string.example/index.html", false),
    ("https://string.example:8443/index.html", false), ("about:blank", false)
}) {
    if (ProfileSecurity.IsPlayerDocument(uri, origin) != expected) throw new Exception(uri);
}
const string state = """{ "set":{"lfm\u004bey":"first-key","lfmKey":"second-key","ext":{"lfmKey":"unrelated"}}, "title":"lfmKey", "other":{"lfmKey":"also-unrelated"} }""";
var expectedBackup = state.Replace("first-key", "").Replace("second-key", "");
if (ProfileSecurity.BackupJson("state", state) != expectedBackup) throw new Exception("state backup");
if (ProfileSecurity.BackupJson("listening", state) != state) throw new Exception("other documents");
Console.WriteLine("10 document policy cases and 2 backup cases passed");

using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
using var archive = new MemoryStream();
using (var zip = new ZipArchive(archive, ZipArchiveMode.Create, leaveOpen: true))
using (var contents = new StreamWriter(zip.CreateEntry("version.txt").Open())) contents.Write("fixture");
var signature = key.SignData(archive.ToArray(), HashAlgorithmName.SHA256);
var temp = Directory.CreateTempSubdirectory();
try {
    archive.Position = 0;
    var denied = Path.Combine(temp.FullName, "denied");
    try {
        ProfileSecurity.ExtractVerifiedRelease(archive, new byte[signature.Length], key, denied);
        throw new Exception("Accepted unsigned archive");
    } catch (InvalidDataException) { }
    if (Directory.Exists(denied)) throw new Exception("Wrote before verification");
    archive.Position = 0;
    var release = Path.Combine(temp.FullName, "release");
    var held = ProfileSecurity.ExtractVerifiedRelease(archive, signature, key, release);
    var version = Path.Combine(release, "version.txt");
    if (held.Count != 1 || File.ReadAllText(version) != "fixture") throw new Exception("Signed contents");
    Console.WriteLine("Signed release extraction and refusal before writing passed");
    static bool Refused(Action change) { try { change(); return false; } catch (IOException) { return true; } catch (UnauthorizedAccessException) { return true; } }
    if (!Refused(() => File.WriteAllText(version, "changed")) || !Refused(() => File.Delete(version)) ||
        !Refused(() => File.Move(version, version + ".old")) || !Refused(() => Directory.Move(release, release + "-moved")))
        throw new Exception("An unpacked release file changed while held");
    // the installer's own copies keep it so after String lets go of its handles
    using (var waiting = Process.Start(new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "cmd.exe"), "/d /k")
        { UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true })!) {
        if (ProfileSecurity.ShareHandles(waiting, held) != 0) throw new Exception("Handles not shared");
        foreach (var h in held) h.Dispose();
        if (!Refused(() => File.WriteAllText(version, "changed"))) throw new Exception("Release changed after String let go");
        waiting.Kill();
        waiting.WaitForExit();
    }
    File.WriteAllText(version, "free again");
    using (var escaping = new MemoryStream()) {
        using (var zip = new ZipArchive(escaping, ZipArchiveMode.Create, leaveOpen: true))
        using (var contents = new StreamWriter(zip.CreateEntry("../outside.txt").Open())) contents.Write("escape");
        var escapingSignature = key.SignData(escaping.ToArray(), HashAlgorithmName.SHA256);
        escaping.Position = 0;
        try {
            ProfileSecurity.ExtractVerifiedRelease(escaping, escapingSignature, key, Path.Combine(temp.FullName, "escaping"));
            throw new Exception("Accepted a file outside the release folder");
        } catch (InvalidDataException) { }
        if (File.Exists(Path.Combine(temp.FullName, "outside.txt"))) throw new Exception("Wrote outside the release folder");
    }
    Console.WriteLine("Unpacked release held against changes, also by the installer, and kept inside its folder");
    var song = Path.Combine(temp.FullName, "sample.wav");
    File.WriteAllBytes(song, new byte[] { 1, 2, 3 });
    File.WriteAllText(song + ".string-new", "separate file");
    ProfileSecurity.WriteSibling(song, stream => stream.WriteByte(4), mustExist: true);
    try {
        ProfileSecurity.WriteSibling(song, stream => { stream.WriteByte(5); throw new IOException("fixture"); });
        throw new Exception("Lost staging error");
    } catch (IOException) { }
    if (File.ReadAllBytes(song).Length != 1 || File.ReadAllBytes(song)[0] != 4 ||
        File.ReadAllText(song + ".string-new") != "separate file" ||
        Directory.GetFiles(temp.FullName, ".string-*.tmp").Length != 0) throw new Exception("Staging isolation");
    Console.WriteLine("Atomic replacement, existing sibling preservation and failed-write cleanup passed");
    var source = Path.Combine(temp.FullName, "download.txt");
    var copy = Path.Combine(temp.FullName, "copied.txt");
    File.WriteAllText(source, "sample");
    File.WriteAllText(source + ":Zone.Identifier", "[ZoneTransfer]\r\nZoneId=3\r\n");
    File.SetLastWriteTimeUtc(source, new DateTime(2020, 1, 1, 0, 0, 0, DateTimeKind.Utc));
    File.WriteAllText(copy, "previous");
    ProfileSecurity.CopySibling(source, copy);
    if (File.ReadAllText(copy + ":Zone.Identifier") != File.ReadAllText(source + ":Zone.Identifier") ||
        File.GetLastWriteTimeUtc(copy) != File.GetLastWriteTimeUtc(source)) throw new Exception("File copy metadata");
    Console.WriteLine("Copied file kept its download provenance and timestamp");
    using (var input = new MemoryStream(new byte[] { 1, 2, 3 })) {
        using var exact = GuardedPath.ReadLimited(input, 3);
        if (exact.ReadByte() != 1 || exact.Length != 3) throw new Exception("Exact size resource");
        input.Position = 0;
        try { using var refused = GuardedPath.ReadLimited(input, 2); throw new Exception("Accepted oversized resource"); }
        catch (IOException) { }
    }
    using (var growing = new UnmeasuredInput(new byte[] { 1, 2, 3, 4 })) {
        try { using var refused = GuardedPath.ReadLimited(growing, 2); throw new Exception("Unbounded read"); }
        catch (IOException) { }
        if (growing.Position != 3) throw new Exception("Read past rejection byte");
    }
    Console.WriteLine("Exact size and streamed resource limits passed");
    var folder = Path.Combine(temp.FullName, "nested");
    var child = Path.Combine(folder, "settings.json");
    using (var guard = new GuardedPath(temp.FullName, child, createParents: true)) {
        Directory.CreateDirectory(folder);
        ProfileSecurity.WriteSibling(child, output => output.Write("settings"u8), keepPrevious: true);
        using var input = GuardedPath.ReadFile(child, FileShare.Read);
        if (input.Length != 8) throw new Exception("Ordinary guarded read");
        try {
            Directory.Move(folder, folder + "-moved");
            throw new Exception("Directory moved while pinned");
        } catch (IOException) { }
    }
    Directory.Move(folder, folder + "-moved");
    try {
        using var guard = new GuardedPath(temp.FullName, Path.Combine(temp.FullName, "..", "sample.json"));
        throw new Exception("Accepted path outside the configured root");
    } catch (UnauthorizedAccessException) { }
    Console.WriteLine("Guarded hierarchy creation, reading, directory pin and scope checks passed");
    var link = Path.Combine(temp.FullName, "linked");
    using (var mklink = Process.Start(new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "cmd.exe"),
        "/d /c mklink /J linked nested-moved") { WorkingDirectory = temp.FullName, UseShellExecute = false, CreateNoWindow = true })) {
        mklink.WaitForExit();
        if (mklink.ExitCode != 0) throw new Exception("Could not create directory junction fixture");
    }
    try {
        try {
            using var guard = new GuardedPath(temp.FullName, Path.Combine(link, "settings.json"));
            throw new Exception("Accepted linked parent");
        } catch (UnauthorizedAccessException) { }
        Console.WriteLine("Linked parent refusal passed");
    } finally { Directory.Delete(link); }
} finally { temp.Delete(recursive: true); }

sealed class UnmeasuredInput(byte[] data) : MemoryStream(data)
{
    public override bool CanSeek => false;
}
