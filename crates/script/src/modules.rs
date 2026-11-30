use std::cell::RefCell;
use std::collections::HashMap;

use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{Ctx, Error, Module, Result};

thread_local! {
    static WAITING: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

#[derive(Debug, Default)]
pub struct Listed;

fn taken(name: &str) -> Option<String> {
    WAITING.with(|waiting| waiting.borrow_mut().remove(name))
}

impl Resolver for Listed {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        _base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> Result<String> {
        Ok(name.to_owned())
    }
}

impl Loader for Listed {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> Result<Module<'js, Declared>> {
        let source = taken(name).ok_or_else(|| Error::new_loading(name))?;
        Module::declare(ctx.clone(), name, source)
    }
}

pub fn declared<'js>(ctx: &Ctx<'js>, modules: &[(String, String)], entry: &str) -> Result<Module<'js, Declared>> {
    WAITING.with(|waiting| *waiting.borrow_mut() = modules.iter().cloned().collect());
    let found = all(ctx, modules, entry);
    WAITING.with(|waiting| waiting.borrow_mut().clear());
    found?.ok_or_else(|| Error::new_from_js("entry", "module"))
}

fn all<'js>(ctx: &Ctx<'js>, modules: &[(String, String)], entry: &str) -> Result<Option<Module<'js, Declared>>> {
    let mut main = None;
    let first = modules.iter().filter(|(name, _)| name == entry);
    for (name, _) in first.chain(modules) {
        let Some(source) = taken(name) else { continue };
        let module = Module::declare(ctx.clone(), name.as_str(), source)?;
        if name == entry {
            main = Some(module);
        }
    }
    Ok(main)
}
