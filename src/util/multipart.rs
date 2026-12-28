use actix_multipart::Field;
use actix_web::error::ErrorBadRequest;
use actix_web::Error;
use futures::TryStreamExt;

/// Reads a whole text field. The chunks are joined before decoding, because a
/// network read may end in the middle of a character. Anything that is not
/// UTF-8 is the client's mistake.
pub async fn text_field(field: &mut Field) -> Result<String, Error> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field.try_next().await? {
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| ErrorBadRequest("Invalid UTF-8 in form field"))
}
