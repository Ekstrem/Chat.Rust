UPDATE "ReadModel"."inbox" AS i
SET "SourceProduct" = m."Product"
FROM "ReadModel"."messages" AS m
WHERE i."MessageId" = m."Id" AND i."SourceProduct" IS NULL;

UPDATE "ReadModel"."inbox" AS i
SET "Product" = m."Product"
FROM "ReadModel"."messages" AS m
WHERE i."MessageId" = m."Id" AND (i."Product" IS NULL OR i."Product" = '');

UPDATE "ReadModel"."messages" AS m
SET "To" = (
    SELECT jsonb_agg(jsonb_build_object('Product', m."Product", 'Role', addr.value))
    FROM jsonb_array_elements_text(m."To") AS addr(value)
)
WHERE jsonb_typeof(m."To"->0) = 'string';

UPDATE "ReadModel"."messages" AS m
SET "ReadReceipts" = (
    SELECT jsonb_agg(jsonb_build_object(
        'Product', m."Product",
        'Role', item.value->>'addressee',
        'Moment', (item.value->>'moment')::bigint))
    FROM jsonb_array_elements(m."ReadReceipts") AS item(value)
)
WHERE jsonb_typeof(m."ReadReceipts"->0) = 'object'
  AND m."ReadReceipts"->0 ? 'addressee';
