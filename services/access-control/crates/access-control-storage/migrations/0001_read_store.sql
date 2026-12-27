CREATE SCHEMA IF NOT EXISTS "ReadModel";

CREATE TABLE IF NOT EXISTS "ReadModel"."agent_access" (
    "Id" uuid NOT NULL,
    "Product" varchar(64) NOT NULL,
    "Role" varchar(64) NOT NULL,
    "WriteTargets" jsonb NOT NULL,
    "ReadTargets" jsonb NOT NULL,
    "Delegations" jsonb NOT NULL,
    "Managers" jsonb NOT NULL,
    "Version" bigint NOT NULL,
    CONSTRAINT "PK_agent_access" PRIMARY KEY ("Id")
);
CREATE UNIQUE INDEX IF NOT EXISTS "IX_agent_access_Product_Role"
    ON "ReadModel"."agent_access" ("Product", "Role");

CREATE TABLE IF NOT EXISTS "ReadModel"."delegation_audit" (
    "Id" uuid NOT NULL,
    "At" bigint NOT NULL,
    "Actor" text NOT NULL,
    "Action" text NOT NULL,
    "Delegation" jsonb NOT NULL,
    CONSTRAINT "PK_delegation_audit" PRIMARY KEY ("Id")
);
CREATE INDEX IF NOT EXISTS "IX_delegation_audit_At"
    ON "ReadModel"."delegation_audit" ("At");
