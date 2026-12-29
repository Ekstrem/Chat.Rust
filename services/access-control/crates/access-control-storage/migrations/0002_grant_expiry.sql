UPDATE "ReadModel"."agent_access"
SET "WriteTargets" = (
    SELECT COALESCE(jsonb_agg(CASE WHEN item ? 'expiresAt' THEN item
        ELSE item || jsonb_build_object('expiresAt', 1796774399000) END), '[]'::jsonb)
    FROM jsonb_array_elements("WriteTargets") item),
    "ReadTargets" = (
    SELECT COALESCE(jsonb_agg(CASE WHEN item ? 'expiresAt' THEN item
        ELSE item || jsonb_build_object('expiresAt', 1796774399000) END), '[]'::jsonb)
    FROM jsonb_array_elements("ReadTargets") item);
