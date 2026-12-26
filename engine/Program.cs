// ps5pkg-engine: a small command-line wrapper around LibProsperoPkg.
// Copyright (C) 2026 ps5pkg contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Contract: `ps5pkg-engine <command>` reads one JSON object from stdin and writes
// JSON lines to stdout: {"type":"log"} messages followed by one {"type":"result"}.
// Exit codes: 0 ok, 1 bad request, 2 failed.

using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json.Nodes;
using LibProsperoPkg;
using LibProsperoPkg.Content;
using LibProsperoPkg.PFS;
using LibProsperoPkg.PKG;

var output = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true };
Console.SetOut(Console.Error); // keep stray library output away from the protocol
var gate = new object();

void Send(JsonObject message)
{
    lock (gate) output.WriteLine(message.ToJsonString());
}

void Log(string text) => Send(new JsonObject { ["type"] = "log", ["message"] = text });

int Fail(int code, string error)
{
    Send(new JsonObject { ["type"] = "result", ["ok"] = false, ["error"] = error });
    return code;
}

JsonObject request;
try
{
    using var input = new StreamReader(Console.OpenStandardInput(), Encoding.UTF8);
    request = JsonNode.Parse(input.ReadToEnd())?.AsObject() ?? throw new FormatException("empty request");
}
catch (Exception ex)
{
    return Fail(1, "invalid request: " + ex.Message);
}

string Need(string key) =>
    request[key]?.GetValue<string>() is { Length: > 0 } value ? value : throw new ArgumentException($"missing \"{key}\"");

string? Optional(string key) => request[key]?.GetValue<string>() is { Length: > 0 } value ? value : null;

JsonArray Strings(IEnumerable<string> values) => new(values.Select(v => (JsonNode)JsonValue.Create(v)).ToArray());

JsonArray Checks(ProsperoAcceptanceReport report) => new(report.Checks
    .Select(c => (JsonNode)new JsonObject
    {
        ["name"] = c.Name,
        ["status"] = c.Status.ToString().ToLowerInvariant(),
        ["detail"] = c.Detail,
    })
    .ToArray());

JsonObject Info()
{
    var assembly = typeof(ProsperoPackageBuilder).Assembly;
    var commit = Assembly.GetExecutingAssembly()
        .GetCustomAttributes<AssemblyMetadataAttribute>()
        .FirstOrDefault(a => a.Key == "LibProsperoPkgCommit")?.Value;
    return new JsonObject
    {
        ["engine"] = "LibProsperoPkg",
        ["version"] = assembly.GetName().Version?.ToString(3),
        ["commit"] = commit,
        ["keys_available"] = ProsperoPackageBuilder.KeysAvailable,
        ["sha3"] = LibProsperoPkg.SHA3_256.Implementation,
        ["runtime"] = RuntimeInformation.FrameworkDescription,
    };
}

JsonObject FakeSign()
{
    var source = Need("input");
    var destination = Need("output");
    var bytes = File.ReadAllBytes(source);
    if (!ProsperoFself.IsElf(bytes)) throw new ArgumentException($"{Path.GetFileName(source)} is not a raw ELF file");
    var signed = ProsperoFself.MakeFself(bytes);
    using var stream = new FileStream(destination, FileMode.CreateNew, FileAccess.Write);
    stream.Write(signed);
    return new JsonObject { ["size"] = signed.Length };
}

byte[] HashFile(string path)
{
    using var stream = File.OpenRead(path);
    return LibProsperoPkg.SHA3_256.HashData(stream);
}

// Diagnostic: lets the fallback be compared with an independent implementation.
JsonObject Sha3() => new()
{
    ["sha3_256"] = Convert.ToHexString(LibProsperoPkg.SHA3_256.HashData(File.ReadAllBytes(Need("input")))).ToLowerInvariant(),
    ["stream"] = Convert.ToHexString(HashFile(Need("input"))).ToLowerInvariant(),
};

JsonObject Build()
{
    var source = Need("source");
    var folder = Need("output_dir");
    if (Directory.Exists(folder) && Directory.EnumerateFileSystemEntries(folder).Any())
        throw new ArgumentException("output_dir must be empty");
    // The library writes into SourceFolder; the caller must pass a staging copy.
    var result = ProsperoPackageBuilder.Build(new ProsperoBuildOptions
    {
        Mode = ProsperoPackageMode.Application,
        OutputFormat = ProsperoOutputFormat.DebugImage,
        SourceFolder = source,
        OutputFolder = folder,
        ContentId = Need("content_id"),
        Passcode = Need("passcode"),
        Title = Optional("title") ?? "",
        TitleId = Optional("title_id") ?? "",
        Version = Optional("version") ?? "01.00",
        GenerateParamJsonIfMissing = false,
        FakeSignSelfModules = false,
    }, Log);
    return new JsonObject { ["package"] = Path.GetFullPath(result.OutputPath), ["warnings"] = Strings(result.Warnings) };
}

JsonObject Verify()
{
    var package = Need("package");
    var report = ProsperoPkgValidator.Validate(package, Optional("expected_content_id"));
    var data = new JsonObject { ["accepted"] = report.Accepted, ["checks"] = Checks(report) };
    if (report.Accepted && Optional("extract_to") is { } folder)
    {
        ProsperoPackageManifest manifest;
        try
        {
            manifest = ProsperoPackageExtractor.Extract(package, folder, Need("passcode"), Log);
        }
        catch (ProsperoExtractionException ex)
        {
            throw new InvalidOperationException(
                "The package passed the structure checks, but its contents could not be read back, so it is not verified. " + ex.Message, ex);
        }
        data["content_id"] = manifest.ContentId;
        data["extracted_files"] = manifest.ExtractedFileCount;
    }
    return data;
}

JsonObject Inspect()
{
    var package = Need("package");
    var parsed = ProsperoPkgReader.Read(package);
    var extraction = ProsperoPackageExtractor.Inspect(package);
    return new JsonObject
    {
        ["type"] = parsed.Type.ToString(),
        ["content_id"] = parsed.Header?.ContentId,
        ["retail"] = extraction.IsRetail,
        ["outer_encrypted"] = extraction.OuterEncrypted,
        ["image_size"] = extraction.PfsImageSize,
        ["entries"] = Strings(parsed.Entries.Select(e => e.Id.ToString())),
        ["checks"] = Checks(ProsperoPkgValidator.Validate(parsed)),
    };
}

try
{
    Func<JsonObject>? command = args.FirstOrDefault() switch
    {
        "info" => Info,
        "fakesign" => FakeSign,
        "build" => Build,
        "verify" => Verify,
        "inspect" => Inspect,
        "sha3" => Sha3,
        _ => null,
    };
    if (command is null) return Fail(1, "usage: ps5pkg-engine info|fakesign|build|verify|inspect|sha3");
    var result = command();
    Send(new JsonObject { ["type"] = "result", ["ok"] = true, ["data"] = result });
    return 0;
}
catch (ArgumentException ex)
{
    return Fail(1, ex.Message);
}
catch (Exception ex)
{
    Console.Error.WriteLine(ex);
    return Fail(2, ex.Message);
}
