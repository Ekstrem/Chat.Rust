-- Startup is not an authorization decision. Never invent expiry in the MV:
-- the next projection or a clean replay would erase it. Keep the preimage
-- intact for the separately verified, one-time preserve-legacy-grants command.
DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM "ReadModel"."agent_access"
        CROSS JOIN LATERAL jsonb_array_elements("WriteTargets" || "ReadTargets") AS t(item)
        WHERE NOT (item ?| ARRAY['expiresAt', 'ExpiresAt'])
          AND item->>'revokedAt' IS NULL AND item->>'RevokedAt' IS NULL
    ) THEN
        RAISE EXCEPTION 'Unresolved legacy grants: verify the pre-migration snapshot with preserve-legacy-grants before startup';
    END IF;
END $$;
