using System.Reflection;
using System.Text;
using Chat.Domain;
using Chat.Domain.Abstraction;
using Chat.DomainServices;
using DigiTFactory.Libraries.SeedWorks.TacticalPatterns;

if (args.Length != 1) throw new ArgumentException("Usage: NetChatGolden <output.json>");
var domain = typeof(IChat).Assembly;

object Create(string name, params (string Property, object? Value)[] properties)
{
    var type = domain.GetType($"Chat.Domain.Implementation.{name}", throwOnError: true)!;
    var instance = Activator.CreateInstance(type, nonPublic: true)
                   ?? throw new InvalidOperationException($"Cannot create {name}");
    foreach (var (propertyName, value) in properties)
    {
        type.GetProperty(propertyName, BindingFlags.Instance | BindingFlags.Public)
            ?.SetValue(instance, value);
    }
    return instance;
}

var addresseeItem = Create("MessageAddresseeItem",
    ("Product", "XDiary"), ("Role", "@LM"));
var root = Create("MessageRoot",
    ("Product", "Chat"), ("Role", "@BE"), ("Timestamp", 1765000000000L));
var text = Create("MessageText", ("Value", "Привет 😀"));
var addressee = Create("MessageAddressee",
    ("Items", new[] { (IAddresseeItem)addresseeItem }), ("To", Array.Empty<string>()));
var attachments = Create("MessageAttachments",
    ("Items", new[] { Guid.Parse("00112233-4455-6677-8899-aabbccddeeff") }));
var replyType = domain.GetType("Chat.Domain.Implementation.MessageReply", throwOnError: true)!;
var reply = Activator.CreateInstance(replyType, new object?[] { null })
            ?? throw new InvalidOperationException("Cannot create MessageReply");
var extended = Create("MessageExtendedFields",
    ("Items", new Dictionary<string, string> { ["channel"] = "ops" }));
var readReceipt = Create("MessageReadReceipt",
    ("Product", "XDiary"), ("Role", "@LM"), ("Moment", 1765000001000L), ("Addressee", ""));
var receipts = Create("MessageReceipts",
    ("Items", new[] { (IReadReceipt)readReceipt }));

var values = new Dictionary<string, IValueObject>
{
    ["Root"] = (IValueObject)root,
    ["Text"] = (IValueObject)text,
    ["To"] = (IValueObject)addressee,
    ["Attachments"] = (IValueObject)attachments,
    ["Reply"] = (IValueObject)reply,
    ["ExtendedFields"] = (IValueObject)extended,
    ["ReadReceipts"] = (IValueObject)receipts,
};
var json = ChatValueObjectRegistry.CreateSerializer().Serialize(values);
File.WriteAllText(args[0], json, new UTF8Encoding(false));
Console.WriteLine(json);
