//! Port of `odoo/addons/base/models/image_mixin.py` (unit base-mixins).

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `image.mixin` (a `models.AbstractModel`): the standard set of image fields,
/// one per resolution, all related to `image_1920`.
pub struct ImageMixin;

impl ModelDef for ImageMixin {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("image.mixin")
            .abstract_()
            .description("Image Mixin")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // all image fields are PIL-supported
            FieldDef::image("image_1920")
                .string("Image")
                .image_option("max_width", 1920)
                .image_option("max_height", 1920),
            // resized fields stored (as attachment) for performance
            FieldDef::image("image_1024")
                .string("Image 1024")
                .related("image_1920")
                .image_option("max_width", 1024)
                .image_option("max_height", 1024)
                .store(true),
            FieldDef::image("image_512")
                .string("Image 512")
                .related("image_1920")
                .image_option("max_width", 512)
                .image_option("max_height", 512)
                .store(true),
            FieldDef::image("image_256")
                .string("Image 256")
                .related("image_1920")
                .image_option("max_width", 256)
                .image_option("max_height", 256)
                .store(true),
            FieldDef::image("image_128")
                .string("Image 128")
                .related("image_1920")
                .image_option("max_width", 128)
                .image_option("max_height", 128)
                .store(true),
        ]
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ImageMixin)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldArgs;

    fn image_args(field: &FieldDef) -> (Option<i64>, Option<i64>) {
        match &field.args {
            FieldArgs::Image { max_width, max_height, .. } => (*max_width, *max_height),
            _ => panic!("field {} is not an Image field", field.name),
        }
    }

    /// The size rules of the mixin: `image_1920` holds the original (capped at
    /// 1920), the resized fields relate to it and are stored.
    #[test]
    fn test_image_field_sizes_and_relations() {
        let fields = ImageMixin.fields();
        let by_name: Vec<(&str, &FieldDef)> = fields.iter().map(|f| (f.name.as_str(), f)).collect();

        let (w, h) = image_args(by_name.iter().find(|(n, _)| *n == "image_1920").unwrap().1);
        assert_eq!((w, h), (Some(1920), Some(1920)));

        for (name, size) in [("image_1024", 1024), ("image_512", 512), ("image_256", 256), ("image_128", 128)] {
            let field = by_name.iter().find(|(n, _)| *n == name).expect("resized field").1;
            let (w, h) = image_args(field);
            assert_eq!((w, h), (Some(size), Some(size)), "field {name}");
            // `related="image_1920"`, stored as attachment for performance
            assert_eq!(field.related.as_deref(), Some("image_1920"), "field {name}");
            assert_eq!(field.store, Some(true), "field {name}");
        }

        // the original image field is not related and not stored
        let field = by_name.iter().find(|(n, _)| *n == "image_1920").unwrap().1;
        assert_eq!(field.related, None);
        assert_eq!(field.store, None);
    }
}
