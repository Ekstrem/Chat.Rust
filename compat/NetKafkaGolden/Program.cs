using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using DigiTFactory.Libraries.SeedWorks.Definition;
using DigiTFactory.Libraries.SeedWorks.Events;
using DigiTFactory.Libraries.SeedWorks.Result;
using DigiTFactory.Libraries.SeedWorks.TacticalPatterns;

if (args.Length == 2 && args[0] == "verify-rust")
{
    VerifyRust(args[1]);
    return;
}
if (args.Length != 2) throw new ArgumentException("Usage: NetKafkaGolden <vo-envelope.json> <output.json>");
using var document = JsonDocument.Parse(File.ReadAllText(args[0]));
var values = new Dictionary<string, IValueObject>();
foreach (var item in document.RootElement.EnumerateArray())
{
    var payload = item.GetProperty("payload");
    var fields = payload.EnumerateObject().ToDictionary(
        property => property.Name,
        property => property.Value.Clone());
    values[item.GetProperty("key").GetString()!] = new RawValueObject { Fields = fields };
}

var domainEvent = new DomainEvent<ProbeContext>(
    Guid.Parse("10000000-0000-0000-0000-000000000001"),
    1764999999000L,
    CommandToAggregate.Commit(
        Guid.Parse("20000000-0000-0000-0000-000000000002"),
        "SendMessage", "@BE", 1765000000000L),
    values,
    new ProbeDescription(),
    DomainOperationResultEnum.WithWarnings,
    "test warning");
var assembly = typeof(CommandToAggregate).Assembly;
var kafka = Assembly.LoadFrom(Path.Combine(
    Environment.GetEnvironmentVariable("DtfLibrariesRoot")!,
    "EventBus.Kafka", "bin", "Release", "net8.0", "DigiTFactory.Libraries.EventBus.Kafka.dll"));
var serializer = kafka.GetType("DigiTFactory.Libraries.EventBus.Kafka.DomainEventSerializer", true)!;
var serialize = serializer.GetMethod("Serialize", BindingFlags.Static | BindingFlags.Public)!
    .MakeGenericMethod(typeof(ProbeContext));
var json = (string)serialize.Invoke(null, new object[] { domainEvent })!;
AssertPayload(json);

// The same regression check covers the Postgres Outbox serializer.
var postgres = Assembly.LoadFrom(Path.Combine(
    Environment.GetEnvironmentVariable("DtfLibrariesRoot")!,
    "EventBus.Postgres", "bin", "Release", "net8.0", "DigiTFactory.Libraries.EventBus.Postgres.dll"));
var postgresSerializer = postgres.GetType("DigiTFactory.Libraries.EventBus.Postgres.DomainEventSerializer", true)!;
var toEnvelope = postgresSerializer.GetMethod("ToEnvelope", BindingFlags.Static | BindingFlags.Public)!
    .MakeGenericMethod(typeof(ProbeContext));
var envelope = toEnvelope.Invoke(null, new object[] { domainEvent })!;
var postgresPayload = (string)envelope!.GetType()
    .GetProperty("ChangedValueObjectsJson")!.GetValue(envelope)!;
AssertPayload(postgresPayload, alreadyOuterEnvelope: false);

File.WriteAllText(args[1], json, new UTF8Encoding(false));
Console.WriteLine(json);

static void VerifyRust(string path)
{
    var kafka = Assembly.LoadFrom(Path.Combine(
        Environment.GetEnvironmentVariable("DtfLibrariesRoot")!,
        "EventBus.Kafka", "bin", "Release", "net8.0", "DigiTFactory.Libraries.EventBus.Kafka.dll"));
    var serializer = kafka.GetType("DigiTFactory.Libraries.EventBus.Kafka.DomainEventSerializer", true)!;
    var deserialize = serializer.GetMethod("Deserialize", BindingFlags.Static | BindingFlags.Public)!;
    var envelope = deserialize.Invoke(null, new object[] { File.ReadAllText(path) })!;
    var type = envelope.GetType();
    if ((Guid)type.GetProperty("AggregateId")!.GetValue(envelope)! !=
        Guid.Parse("10000000-0000-0000-0000-000000000001"))
        throw new InvalidOperationException("Rust aggregateId did not survive .NET deserialization");
    var changed = (string)type.GetProperty("ChangedValueObjectsJson")!.GetValue(envelope)!;
    AssertPayload(changed, alreadyOuterEnvelope: false);
    Console.WriteLine("Rust envelope accepted by the actual .NET Kafka deserializer");
}

static void AssertPayload(string json, bool alreadyOuterEnvelope = true)
{
    using var document = JsonDocument.Parse(json);
    var root = document.RootElement;
    var changed = alreadyOuterEnvelope
        ? root.GetProperty("changedValueObjectsJson").GetString()!
        : json;
    using var values = JsonDocument.Parse(changed);
    if (values.RootElement.GetProperty("Root").GetProperty("product").GetString() != "Chat" ||
        values.RootElement.GetProperty("Text").GetProperty("value").GetString() != "Привет 😀")
        throw new InvalidOperationException("VO payload was lost during transport serialization");
}

public sealed class ProbeContext : IBoundedContext { }
public sealed class ProbeDescription : IBoundedContextDescription
{
    public string ContextName => "Chat";
    public int MicroserviceVersion => 1;
}
public sealed class RawValueObject : IValueObject
{
    [JsonExtensionData]
    public Dictionary<string, JsonElement> Fields { get; set; } = new();
}
