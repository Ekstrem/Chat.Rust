using System.Globalization;
using Messages.Api.Controllers;
using Messages.Storage;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Hosting.Server;
using Microsoft.AspNetCore.Mvc.Testing;
using Microsoft.AspNetCore.TestHost;
using Microsoft.Extensions.Configuration;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.OpenApi.Writers;
using Swashbuckle.AspNetCore.Swagger;

if (args.Length != 2)
{
    Console.Error.WriteLine("Usage: DotnetMessagesOpenApi <chat-checkout> <output.json>");
    return 2;
}

var contentRoot = Path.GetFullPath(Path.Combine(args[0], "src", "Messages.Api"));
if (!File.Exists(Path.Combine(contentRoot, "Messages.Api.csproj")))
{
    Console.Error.WriteLine($"Messages.Api.csproj not found under {contentRoot}");
    return 2;
}

var outputPath = Path.GetFullPath(args[1]);
using var factory = new MessagesFactory(contentRoot);
var server = StartTestServer(factory);
var environment = server.Services.GetRequiredService<IHostEnvironment>();
if (!ReferenceEquals(server, server.Services.GetRequiredService<IServer>()) ||
    !environment.IsEnvironment("Testing") ||
    Path.GetFullPath(environment.ContentRootPath) != contentRoot)
{
    throw new InvalidOperationException("Messages.Api did not start on TestServer with the expected Testing environment and content root.");
}

// Ask the original registration for exactly the document Swashbuckle generates.
// Do not add a route, filters, schemas, security metadata, or substitute API services.
var document = factory.Services.GetRequiredService<ISwaggerProvider>().GetSwagger("v1");
using var buffer = new StringWriter(CultureInfo.InvariantCulture);
var writer = new OpenApiJsonWriter(buffer);
document.SerializeAsV3(writer);
writer.Flush();
Directory.CreateDirectory(Path.GetDirectoryName(outputPath)!);
File.WriteAllText(outputPath, buffer.ToString() + "\n");
Console.WriteLine($"Wrote {document.Paths.Count} OpenAPI paths to {outputPath}");
return 0;

static TestServer StartTestServer(MessagesFactory factory)
{
    // Mvc.Testing 8.0.11 probes for the MSBuild-generated manifest in the
    // current directory before ConfigureWebHost gets to set the content root.
    // The extractor runs outside Chat.sln, so use the manifest beside the DLL.
    var callerDirectory = Directory.GetCurrentDirectory();
    try
    {
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        return factory.Server;
    }
    finally
    {
        Directory.SetCurrentDirectory(callerDirectory);
    }
}

internal sealed class MessagesFactory(string contentRoot) : WebApplicationFactory<MessagesController>
{
    protected override void ConfigureWebHost(IWebHostBuilder builder)
    {
        builder.UseContentRoot(contentRoot);
        builder.UseEnvironment("Testing");
        builder.ConfigureAppConfiguration((_, configuration) => configuration.AddInMemoryCollection(
            new Dictionary<string, string?>
            {
                ["Urls"] = "http://127.0.0.1:1",
                ["ConnectionStrings:CommandDb"] = PlaceholderDatabase,
                ["ConnectionStrings:ReadDb"] = PlaceholderDatabase,
                ["Services:AccessControl"] = "http://127.0.0.1:1/",
                ["Services:AccessControlToken"] = null,
                ["AuthMode"] = "required",
                ["Jwt:SigningKey"] = null,
            }));
        builder.ConfigureTestServices(services =>
        {
            // Testing skips migrations. Suppress only the background job that
            // would later open PostgreSQL; endpoint and Swagger metadata are unchanged.
            var sync = services.Single(service => service.ServiceType == typeof(IHostedService) &&
                service.ImplementationType == typeof(IntegrationEventSyncService));
            services.Remove(sync);
        });
    }

    private const string PlaceholderDatabase =
        "Host=127.0.0.1;Port=1;Database=metadata_only;Username=metadata_only;Timeout=1;SSL Mode=Disable";
}
