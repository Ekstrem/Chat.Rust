using System.Text.Json;
using AccessControl.Storage;
using DigiTFactory.Libraries.CommandRepository.Postgres.Entities;

var path = args.Length == 1 ? args[0] : throw new ArgumentException("Rust event JSON path required");
var entries = JsonSerializer.Deserialize<DomainEventEntry[]>(File.ReadAllText(path),
    new JsonSerializerOptions(JsonSerializerDefaults.Web))
    ?? throw new InvalidDataException("No Rust DomainEventEntry rows");
var model = AccessEventSerializer.Rehydrate(entries, new AccessValueObjectSerializer());
if (model.Root.Product != "Chat" || model.Root.Role != "@BE" || model.WriteAccess.Targets.Count != 1)
    throw new Exception("Unexpected replayed AgentAccess");
var target = model.WriteAccess.Targets.Single();
if (target.Target != "@TE@Chat" || target.ExpiresAt != 5_000 || model.Version != 1_000)
    throw new Exception("Rust event content mismatch");
Console.WriteLine($"PASS .NET rehydrated Rust event: {model.Root.Role}@{model.Root.Product}, version={model.Version}, target={target.Target}");
