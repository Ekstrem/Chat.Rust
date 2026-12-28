using System.Reflection;
using Xunit;

if (args.Length < 1) throw new ArgumentException("assembly name required");
var assemblyName = args[0];
var filter = args.Length > 1 ? args[1] : string.Empty;
var solutionRoot = Environment.GetEnvironmentVariable("CHAT_DOTNET_SRC") ?? Path.GetFullPath("src");
var assemblyPath = Path.Combine(solutionRoot, assemblyName, "bin", "Release", "net8.0", assemblyName + ".dll");
var assembly = Assembly.LoadFrom(assemblyPath);
AppDomain.CurrentDomain.SetData("APP_CONTEXT_BASE_DIRECTORY", solutionRoot);
Directory.SetCurrentDirectory(solutionRoot);
var cases = assembly.GetTypes()
    .SelectMany(type => type.GetMethods(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
        .Where(method => method.GetCustomAttribute<FactAttribute>() is not null)
        .SelectMany(method => method.GetCustomAttribute<TheoryAttribute>() is null
            ? new[] { (type, method, values: (object[]?)null, suffix: string.Empty) }
            : method.GetCustomAttributes<InlineDataAttribute>().SelectMany(data => data.GetData(method))
                .Select((row, index) => (type, method, values: row ?? new object?[] { null }, suffix: $"[{index}:{(row is null ? "null" : string.Join(",", row.Select(value => value ?? "null")))}]"))))
    .Where(item => string.IsNullOrEmpty(filter) || item.method.Name.Contains(filter, StringComparison.Ordinal))
    .OrderBy(item => item.type.FullName).ThenBy(item => item.method.Name).ThenBy(item => item.suffix)
    .ToArray();
if (cases.Length == 0) throw new Exception($"No tests discovered in {assemblyName}");
var failed = 0;
var skipped = 0;
foreach (var group in cases.GroupBy(item => item.type))
{
    var fixtureTypes = group.Key.GetInterfaces()
        .Where(type => type.IsGenericType && type.GetGenericTypeDefinition() == typeof(IClassFixture<>))
        .Select(type => type.GetGenericArguments()[0]).ToArray();
    var fixtures = new Dictionary<Type, object>();
    try
    {
        foreach (var fixtureType in fixtureTypes)
        {
            var fixture = Activator.CreateInstance(fixtureType)!;
            fixtures.Add(fixtureType, fixture);
            if (fixture is IAsyncLifetime lifetime) await lifetime.InitializeAsync();
        }
        foreach (var (_, method, values, suffix) in group)
        {
            if (method.GetCustomAttribute<FactAttribute>()!.Skip is not null)
            {
                skipped++;
                Console.WriteLine($"SKIP {group.Key.FullName}.{method.Name}{suffix}");
                continue;
            }
            object? instance = null;
            try
            {
                var constructor = group.Key.GetConstructors().OrderByDescending(ctor => ctor.GetParameters().Length).First();
                var arguments = constructor.GetParameters().Select(parameter =>
                    fixtures.TryGetValue(parameter.ParameterType, out var fixture) ? fixture
                    : parameter.ParameterType == group.Key ? null
                    : throw new InvalidOperationException($"No fixture {parameter.ParameterType} for {group.Key}")).ToArray();
                instance = Activator.CreateInstance(group.Key, arguments);
                if (instance is IAsyncLifetime lifetime) await lifetime.InitializeAsync();
                var value = method.Invoke(instance, values);
                if (value is Task task) await task;
                Console.WriteLine($"PASS {group.Key.FullName}.{method.Name}{suffix}");
            }
            catch (Exception error)
            {
                failed++;
                Console.WriteLine($"FAIL {group.Key.FullName}.{method.Name}{suffix}: {(error is TargetInvocationException { InnerException: not null } ? error.InnerException : error)}");
            }
            finally
            {
                if (instance is IAsyncLifetime lifetime) await lifetime.DisposeAsync();
                if (instance is IDisposable disposable) disposable.Dispose();
            }
        }
    }
    finally
    {
        foreach (var fixture in fixtures.Values.Reverse())
        {
            if (fixture is IAsyncLifetime lifetime) await lifetime.DisposeAsync();
            if (fixture is IDisposable disposable) disposable.Dispose();
        }
    }
}
Console.WriteLine($"Direct {assemblyName}: {cases.Length - failed - skipped} passed; {failed} failed; {skipped} skipped; {cases.Length} total");
return failed == 0 ? 0 : 1;
