using System.Reflection;
using AccessControl.ApiTests;
using Xunit;

var tests = typeof(ServiceTokenRightsTests).Assembly.GetTypes()
    .SelectMany(type => type.GetMethods(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)
        .Where(method => method.GetCustomAttribute<FactAttribute>() is not null)
        .Select(method => (type, method)))
    .OrderBy(item => item.type.FullName).ThenBy(item => item.method.Name).ToArray();
if (tests.Length == 0) throw new Exception("No xUnit facts discovered");
var failed = 0;
foreach (var (type, method) in tests)
{
    var instance = Activator.CreateInstance(type);
    try
    {
        var value = method.Invoke(instance, null);
        if (value is Task task) await task;
        if (instance is IAsyncLifetime asyncLifetime) await asyncLifetime.DisposeAsync();
        if (instance is IDisposable disposable) disposable.Dispose();
        Console.WriteLine($"PASS {type.FullName}.{method.Name}");
    }
    catch (Exception error)
    {
        failed++;
        Console.WriteLine($"FAIL {type.FullName}.{method.Name}: {(error is TargetInvocationException { InnerException: not null } ? error.InnerException : error)}");
    }
}
Console.WriteLine($"Direct xUnit invocation: {tests.Length - failed} passed; {failed} failed; {tests.Length} total");
return failed == 0 ? 0 : 1;
