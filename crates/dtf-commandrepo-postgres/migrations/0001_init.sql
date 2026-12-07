CREATE SCHEMA IF NOT EXISTS "Commands";

CREATE TABLE IF NOT EXISTS "Commands"."DomainEvents" (
    "Id" uuid NOT NULL,
    "Version" bigint NOT NULL,
    "CorrelationToken" uuid NOT NULL,
    "BoundedContext" varchar(256) NOT NULL,
    "CommandName" varchar(256) NOT NULL,
    "SubjectName" varchar(256) NOT NULL,
    "ChangedValueObjectsJson" jsonb NULL,
    "Result" varchar(1024) NULL,
    "CreatedAt" timestamptz NOT NULL,
    CONSTRAINT "PK_DomainEvents" PRIMARY KEY ("Id", "Version")
);

-- Unlike the original .NET mapping, correlation tokens are idempotency keys.
CREATE UNIQUE INDEX IF NOT EXISTS "IX_DomainEvents_CorrelationToken"
    ON "Commands"."DomainEvents" ("CorrelationToken");
CREATE INDEX IF NOT EXISTS "IX_DomainEvents_CreatedAt"
    ON "Commands"."DomainEvents" ("CreatedAt");
CREATE INDEX IF NOT EXISTS "IX_DomainEvents_BoundedContext_Version_Id"
    ON "Commands"."DomainEvents" ("BoundedContext", "Version", "Id");

CREATE TABLE IF NOT EXISTS "Commands"."Snapshots" (
    "Id" uuid NOT NULL,
    "Version" bigint NOT NULL,
    "AggregateJson" jsonb NOT NULL,
    "CreatedAt" timestamptz NOT NULL,
    CONSTRAINT "PK_Snapshots" PRIMARY KEY ("Id", "Version")
);
CREATE INDEX IF NOT EXISTS "IX_Snapshots_Id"
    ON "Commands"."Snapshots" ("Id");

CREATE TABLE IF NOT EXISTS "Commands"."AggregateStates" (
    "Id" uuid NOT NULL,
    "Version" bigint NOT NULL,
    "AggregateJson" jsonb NOT NULL,
    "UpdatedAt" timestamptz NOT NULL,
    CONSTRAINT "PK_AggregateStates" PRIMARY KEY ("Id")
);
