using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace StringApp;

// Keep each checked directory in place for the operation. A relative name check alone
// cannot tell whether a directory inside the profile points somewhere else.
internal sealed class GuardedPath : IDisposable
{
    readonly List<SafeFileHandle> directories = new();

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, ExactSpelling = true)]
    static extern SafeFileHandle CreateFileW(string name, uint access, FileShare share,
        IntPtr security, uint disposition, uint flags, IntPtr template);

    static SafeFileHandle Open(string path, bool directory, FileShare share)
    {
        const uint readAttributes = 0x80, readData = 1, existing = 3;
        const uint openReparsePoint = 0x00200000, backupSemantics = 0x02000000;
        var file = CreateFileW(path, readAttributes | readData, share, IntPtr.Zero, existing,
            openReparsePoint | (directory ? backupSemantics : 0), IntPtr.Zero);
        if (file.IsInvalid)
        {
            int error = Marshal.GetLastPInvokeError();
            file.Dispose();
            throw new IOException("Couldn't open " + Path.GetFileName(path), new Win32Exception(error));
        }
        try
        {
            var flags = File.GetAttributes(file);
            if ((flags & FileAttributes.ReparsePoint) != 0 || directory != flags.HasFlag(FileAttributes.Directory))
                throw new UnauthorizedAccessException("String requires an ordinary file or folder here");
            return file;
        }
        catch { file.Dispose(); throw; }
    }

    internal GuardedPath(string root, string full, bool createParents = false)
    {
        root = Path.GetFullPath(root);
        string relative = Path.GetRelativePath(root, Path.GetFullPath(full));
        if (Path.IsPathRooted(relative)) throw new UnauthorizedAccessException("Outside String's folder");
        string[] parts = relative.Split(Path.DirectorySeparatorChar);
        foreach (var part in parts)
            if (part.Length == 0 || part.EndsWith('.') || part.EndsWith(' ') || part.Contains(':'))
                throw new UnauthorizedAccessException("Invalid path in String's folder");
        try
        {
            // Windows opens the destination directory for child creation/rename. Share writes,
            // but hold delete sharing closed until the checked operation finishes.
            directories.Add(Open(root, true, FileShare.ReadWrite));
            for (int i = 0; i < parts.Length - 1; ++i)
            {
                root = Path.Combine(root, parts[i]);
                if (createParents) Directory.CreateDirectory(root);
                directories.Add(Open(root, true, FileShare.ReadWrite));
            }
        }
        catch { Dispose(); throw; }
    }

    // Read the object checked by handle even if its name later changes.
    internal static FileStream ReadFile(string path, FileShare share) => new(Open(path, false, share), FileAccess.Read);

    internal static MemoryStream ReadResource(string root, string path, int limit)
    {
        using var guard = new GuardedPath(root, path);
        using var file = ReadFile(path, FileShare.ReadWrite | FileShare.Delete);
        return ReadLimited(file, limit);
    }

    internal static MemoryStream ReadLimited(Stream input, int limit)
    {
        long length = input.CanSeek ? input.Length : 0;
        if (length > limit) throw new IOException("File exceeds the size limit");
        var result = new MemoryStream((int)length);
        var buffer = new byte[81920];
        for (;;)
        {
            int remaining = limit - (int)result.Length;
            int read = input.Read(buffer, 0, Math.Min(buffer.Length, remaining + 1));
            if (read > remaining) throw new IOException("File exceeds the size limit");
            if (read == 0) break;
            result.Write(buffer, 0, read);
        }
        result.Position = 0;
        return result;
    }

    public void Dispose()
    {
        for (int i = directories.Count - 1; i >= 0; --i) directories[i].Dispose();
        directories.Clear();
    }
}
