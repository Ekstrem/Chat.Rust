use board_contracts::BoardCursorCodec;

const GOLDEN: &str = include_str!("../../../../../docs/Discovery/Board/golden/cursor.json");
const KEY: &str = "board-fixture-only-signing-key-not-for-production-2026";

#[test]
fn dotnet_cursor_is_byte_compatible_and_tampering_is_rejected() {
    let golden: serde_json::Value = serde_json::from_str(GOLDEN).unwrap();
    let codec = BoardCursorCodec::new(KEY).unwrap();
    let cursor = codec.encode(7, "Chat", "Chat|@BE|agent", "status=В работе", "BE-001");
    assert_eq!(cursor, golden["cursor"].as_str().unwrap());
    let decoded = codec.decode(&cursor).unwrap();
    assert_eq!(decoded.generation, 7);
    assert_eq!(decoded.product, "Chat");
    assert_eq!(decoded.subject, "Chat|@BE|agent");
    assert_eq!(decoded.filter, "status=В работе");
    assert_eq!(decoded.card_id, "BE-001");
    assert!(codec.decode(golden["tampered"].as_str().unwrap()).is_err());
    assert!(codec.decode("not-a-cursor").is_err());
}
