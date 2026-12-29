INSERT INTO "ReadModel"."last_read" ("Id", "Product", "Role", "LastReadAt")
SELECT gen_random_uuid(), '', "Role", "LastReadAt"
FROM "ReadModel"."last_read"
WHERE "Product" = 'Chat'
ON CONFLICT ("Product", "Role") DO NOTHING;
