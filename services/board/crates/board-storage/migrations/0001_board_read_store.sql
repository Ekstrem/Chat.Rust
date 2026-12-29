CREATE SCHEMA IF NOT EXISTS board;

CREATE TABLE IF NOT EXISTS board.board_sync (
    "Product" varchar(64) NOT NULL,
    "ActiveGeneration" bigint NULL,
    "MaxPublishedEpoch" bigint NULL,
    "LastCheckedAt" timestamptz NULL,
    "LastSuccessfulCheckAt" timestamptz NULL,
    "LastAttemptResult" varchar(1000) NOT NULL,
    CONSTRAINT "PK_board_sync" PRIMARY KEY ("Product")
);
CREATE TABLE IF NOT EXISTS board.board_generation (
    "Product" varchar(64) NOT NULL,
    "Generation" bigint NOT NULL,
    "CommitSha" varchar(64) NOT NULL,
    "RulesVersion" varchar(64) NOT NULL,
    "RulesEpoch" bigint NOT NULL,
    "PublishedAt" timestamptz NOT NULL,
    CONSTRAINT "PK_board_generation" PRIMARY KEY ("Product", "Generation")
);
CREATE TABLE IF NOT EXISTS board.board_card (
    "Product" varchar(64) NOT NULL,
    "Generation" bigint NOT NULL,
    "CardId" varchar(128) NOT NULL,
    "Title" text NOT NULL,
    "Status" varchar(64) NOT NULL,
    "SourcePath" varchar(1024) NOT NULL,
    "NextAction" text NULL,
    "NextRole" varchar(64) NULL,
    "BlockReason" text NULL,
    "UnblockCondition" text NULL,
    "Diagnostic" text NULL,
    CONSTRAINT "PK_board_card" PRIMARY KEY ("Product", "Generation", "CardId")
);
CREATE INDEX IF NOT EXISTS "IX_board_card_status"
    ON board.board_card ("Product", "Generation", "Status", "CardId");
CREATE INDEX IF NOT EXISTS "IX_board_card_next_role"
    ON board.board_card ("Product", "Generation", "NextRole", "CardId");
