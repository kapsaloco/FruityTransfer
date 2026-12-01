use crate::http::{server::common::error::AppError, MAX_CONTROL_BODY_BYTES};
use bytes::Bytes;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::{
    body::{Body, Incoming},
    StatusCode,
};
use serde::de::DeserializeOwned;
use std::time::Duration;

const CONTROL_BODY_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) async fn collect_control_body<B>(body: B) -> Result<Bytes, AppError>
where
    B: Body<Data = Bytes>,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let result = tokio::time::timeout(
        CONTROL_BODY_TIMEOUT,
        Limited::new(body, MAX_CONTROL_BODY_BYTES).collect(),
    )
    .await
    .map_err(|_| AppError::Status(StatusCode::REQUEST_TIMEOUT))?;
    let body = result.map_err(|error| {
        if error.is::<LengthLimitError>() {
            AppError::Status(StatusCode::PAYLOAD_TOO_LARGE)
        } else {
            AppError::BadRequest("Could not read the request body".to_owned())
        }
    })?;
    Ok(body.to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use http_body_util::{Full, StreamBody};
    use hyper::body::Frame;
    use std::convert::Infallible;

    #[tokio::test]
    async fn control_request_reader_enforces_byte_budget() {
        let body = Full::new(Bytes::from(vec![0; MAX_CONTROL_BODY_BYTES]));
        assert_eq!(
            collect_control_body(body).await.unwrap().len(),
            MAX_CONTROL_BODY_BYTES
        );

        let chunks = [
            Bytes::from(vec![0; MAX_CONTROL_BODY_BYTES]),
            Bytes::from_static(b" "),
        ];
        let body = StreamBody::new(stream::iter(
            chunks.map(|chunk| Ok::<_, Infallible>(Frame::data(chunk))),
        ));
        assert!(matches!(
            collect_control_body(body).await,
            Err(AppError::Status(StatusCode::PAYLOAD_TOO_LARGE))
        ));
    }
}

pub(crate) trait CollectToJson {
    async fn collect_to_json<T: DeserializeOwned>(self) -> Result<T, AppError>;
}

impl CollectToJson for Incoming {
    async fn collect_to_json<T: DeserializeOwned>(self) -> Result<T, AppError> {
        let bytes = collect_control_body(self).await?;
        serde_json::from_slice::<T>(&bytes).map_err(|err| {
            tracing::warn!("Failed to parse JSON body: {err:#}");
            AppError::BadRequest("Invalid JSON body".to_string())
        })
    }
}
