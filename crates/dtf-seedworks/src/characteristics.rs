use uuid::Uuid;

pub trait HasKey<K> {
    fn key(&self) -> K;
}

pub trait HasVersion {
    fn version(&self) -> i64;
}

pub trait HasCorrelationToken {
    fn correlation_token(&self) -> Uuid;
}

pub trait CommandSubject {
    fn command_name(&self) -> &str;
    fn subject_name(&self) -> &str;
}

pub trait HasParent<K> {
    fn parent(&self) -> K;
}

pub trait HasPrevious<K> {
    fn previous(&self) -> Option<K>;
}

pub trait HasNext<K> {
    fn next(&self) -> Option<K>;
}
