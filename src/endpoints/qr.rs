use crate::args::{Args, ARGS};
use crate::endpoints::errors::ErrorTemplate;
use crate::pasta::{slug_to_id, Pasta};
use crate::util::misc::{self, remove_expired};
use crate::AppState;
use actix_web::{get, web, HttpResponse};
use askama::Template;

#[derive(Template)]
#[template(path = "qr.html")]
struct QRTemplate<'a> {
    qr: &'a String,
    pasta: &'a Pasta,
    args: &'a Args,
}

#[get("/qr/{id}")]
pub async fn getqr(data: web::Data<AppState>, id: web::Path<String>) -> HttpResponse {
    // get access to the pasta collection
    let mut pastas = data.lock_pastas();

    let u64_id = slug_to_id(&id);

    // remove expired pastas (including this one if needed)
    remove_expired(&mut pastas);

    // find the index of the pasta in the collection based on u64 id
    let mut index: usize = 0;
    let mut found: bool = false;
    for (i, pasta) in pastas.iter().enumerate() {
        if Some(pasta.id) == u64_id {
            index = i;
            found = true;
            break;
        }
    }

    if found {
        let short_path = ARGS.short_path.as_ref().filter(|short| !short.0.is_empty());

        // generate the QR code as an SVG - if its a file or text pastas, this will point to the /upload endpoint, otherwise to the /url endpoint, essentially directly taking the user to the url stored in the pasta
        let svg = misc::string_to_qr_svg(&match pastas[index].pasta_type.as_str() {
            "url" => match short_path {
                Some(short) => format!("{short}/u/{id}"),
                _ => format!("{}/url/{}", &ARGS.public_path_as_str(), &id),
            },
            _ => match short_path {
                Some(short) => format!("{short}/p/{id}"),
                _ => format!("{}/upload/{}", &ARGS.public_path_as_str(), &id),
            },
        });

        // serve qr code in template
        return HttpResponse::Ok().content_type("text/html; charset=utf-8").body(
            QRTemplate {
                qr: &svg,
                pasta: &pastas[index],
                args: &ARGS,
            }
            .render()
            .unwrap(),
        );
    }

    // otherwise
    // send pasta not found error
    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap())
}
