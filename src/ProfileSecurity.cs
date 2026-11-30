using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace StringApp;

internal static class ProfileSecurity
{
    static string TemporarySibling(string path) =>
        Path.Combine(Path.GetDirectoryName(path)!, ".string-" + Guid.NewGuid().ToString("N") + ".tmp");

    // Use Windows' file copy to retain alternate streams (including download provenance) and timestamps.
    internal static void CopySibling(string source, string destination)
    {
        if (string.Equals(Path.GetFullPath(source), Path.GetFullPath(destination), StringComparison.OrdinalIgnoreCase))
            throw new IOException("Source and destination are the same file");
        string temp = TemporarySibling(destination);
        try { File.Copy(source, temp, overwrite: false); }
        catch (IOException e) when ((e.HResult & 0xffff) is 80 or 183) { throw; }
        catch { try { File.Delete(temp); } catch { } throw; }
        try { File.Move(temp, destination, overwrite: true); }
        catch { try { File.Delete(temp); } catch { } throw; }
    }

    // Stage in the destination directory so the final rename is atomic, including on a shared music drive.
    internal static void WriteSibling(string path, Action<Stream> write, bool keepPrevious = false, bool mustExist = false)
    {
        var temp = TemporarySibling(path);
        var created = false;
        try
        {
            using (var file = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                created = true;
                write(file);
            }
            if (mustExist || (keepPrevious && File.Exists(path)))
                File.Replace(temp, path, keepPrevious ? path + ".bak" : null);
            else File.Move(temp, path, overwrite: !keepPrevious);
            created = false;
        }
        finally { if (created) { try { File.Delete(temp); } catch { } } }
    }

    // Verifies the archive, then unpacks it from the same open handle. Each file is written, then opened again with
    // writers and deleters kept out and checked against the bytes the signed archive held. The returned handles keep
    // the unpacked release exactly as verified while they're open (which also keeps its folders from being renamed):
    // the updater holds them until String closes and gives the installer its own copies.
    internal static List<SafeFileHandle> ExtractVerifiedRelease(Stream archive, byte[] signature, ECDsa key, string destination)
    {
        if (!key.VerifyData(archive, signature, HashAlgorithmName.SHA256))
            throw new InvalidDataException("The download isn't signed with String's release key, so it wasn't installed");
        archive.Position = 0;
        var root = Path.GetFullPath(destination).TrimEnd('\\');
        Directory.CreateDirectory(root);
        var held = new List<SafeFileHandle>();
        try
        {
            using var zip = new ZipArchive(archive, ZipArchiveMode.Read, leaveOpen: true);
            var buffer = new byte[81920];
            foreach (var entry in zip.Entries)
            {
                var path = Path.GetFullPath(Path.Combine(root, entry.FullName));
                if (!path.StartsWith(root + "\\", StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException("The release names a file outside its folder");
                if (entry.FullName.EndsWith('/') || entry.FullName.EndsWith('\\'))
                {
                    Directory.CreateDirectory(path);
                    continue;
                }
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                byte[] written;
                using (var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
                {
                    using (var src = entry.Open())
                    using (var dst = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                        for (int n; (n = src.Read(buffer)) > 0;) { hash.AppendData(buffer, 0, n); dst.Write(buffer, 0, n); }
                    written = hash.GetHashAndReset();
                }
                var file = File.OpenHandle(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                held.Add(file);
                using (var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
                {
                    long at = 0;
                    for (int n; (n = RandomAccess.Read(file, buffer, at)) > 0; at += n) hash.AppendData(buffer, 0, n);
                    if (!hash.GetHashAndReset().AsSpan().SequenceEqual(written))
                        throw new InvalidDataException("A file of the release changed while it was unpacked: not installed");
                }
            }
            return held;
        }
        catch
        {
            foreach (var h in held) h.Dispose();
            throw;
        }
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DuplicateHandle(IntPtr sourceProcess, SafeHandle source, IntPtr targetProcess, out IntPtr target, uint access, bool inherit, uint options);
    [DllImport("kernel32.dll")]
    static extern IntPtr GetCurrentProcess();

    // Gives a started process its own copies of the handles (same access, same sharing), so the files stay as they are
    // for as long as that process runs, even after String has closed. 0, or the Windows error of the first refused.
    internal static int ShareHandles(Process child, IEnumerable<SafeFileHandle> files)
    {
        var error = 0;
        foreach (var file in files)
            if (!DuplicateHandle(GetCurrentProcess(), file, child.Handle, out _, 0, false, 2 /* DUPLICATE_SAME_ACCESS */) && error == 0)
                error = Marshal.GetLastPInvokeError();
        return error;
    }

    // Only the bundled player document owns the native bridge. Media, themes and add-ons are subresources.
    internal static bool IsPlayerDocument(string address, string origin) =>
        Uri.TryCreate(address, UriKind.Absolute, out var uri)
        && uri.GetLeftPart(UriPartial.Path).Equals(origin + "index.html", StringComparison.Ordinal)
        && uri.UserInfo.Length == 0;

    // Keep unknown settings and the original serialization. Older players preserve settings from newer versions.
    internal static string BackupJson(string name, string json)
    {
        if (name != "state" || (!json.Contains("lfmKey") && !json.Contains("\\u"))) return json;
        var bytes = Encoding.UTF8.GetBytes(json);
        var reader = new Utf8JsonReader(bytes);
        using var copy = new MemoryStream();
        int copied = 0;
        bool inSettings = false;
        while (reader.Read())
        {
            if (reader.TokenType != JsonTokenType.PropertyName) continue;
            if (reader.CurrentDepth == 1)
            {
                inSettings = reader.ValueTextEquals("set"u8) && reader.Read() && reader.TokenType == JsonTokenType.StartObject;
                continue;
            }
            if (!inSettings || reader.CurrentDepth != 2 || !reader.ValueTextEquals("lfmKey"u8)) continue;
            if (!reader.Read()) throw new JsonException("Missing setting value");
            int start = checked((int)reader.TokenStartIndex);
            reader.Skip();
            copy.Write(bytes, copied, start - copied);
            copy.Write("\"\""u8);
            copied = checked((int)reader.BytesConsumed);
        }
        if (copied == 0) return json;
        copy.Write(bytes, copied, bytes.Length - copied);
        return Encoding.UTF8.GetString(copy.GetBuffer(), 0, (int)copy.Length);
    }
}
