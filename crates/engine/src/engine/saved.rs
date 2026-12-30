//! Copies that have a name, so that one click starts them again. They know their drives, whatever letter those have today.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    id: i64,
    name: String,
    work: Work,
    sources: Vec<Place>,
    target: Place,
    options: Options,
}

#[derive(Debug, Clone, Serialize)]
struct Saved {
    id: i64,
    name: String,
    work: Work,
    sources: Vec<PathBuf>,
    target: PathBuf,
    target_drive: String,
    options: Options,
    /// Drives that are not connected right now.
    away: Vec<String>,
}

impl Kept {
    fn places(&self) -> impl Iterator<Item = &Place> {
        self.sources.iter().chain([&self.target])
    }

    fn view(&self) -> Saved {
        let mut away: Vec<String> = Vec::new();
        for place in self.places().filter(|p| p.now().is_none()) {
            if !away.contains(&place.drive()) {
                away.push(place.drive());
            }
        }
        let where_ = |p: &Place| p.now().unwrap_or_else(|| p.shown());
        Saved {
            id: self.id,
            name: self.name.clone(),
            work: self.work,
            sources: self.sources.iter().map(where_).collect(),
            target: where_(&self.target),
            target_drive: self.target.drive(),
            options: self.options.clone(),
            away,
        }
    }
}

const SETTING: &str = "saved";

impl Engine {
    fn kept(&self) -> Result<Vec<Kept>, String> {
        let text = self.store.setting(SETTING)?;
        text.map_or(Ok(Vec::new()), |t| serde_json::from_str(&t).map_err(|e| format!("The saved copies: {e}")))
    }

    fn keep(&self, all: &[Kept]) -> Result<(), String> {
        self.store.set_setting(SETTING, &serde_json::to_string(all).map_err(|e| e.to_string())?)?;
        self.tell(&Happened::Saved);
        Ok(())
    }

    fn saved_set(&self, args: &Value) -> Answer {
        let id: Option<i64> = given(args, "id")?;
        let name = given::<String>(args, "name")?.trim().to_string();
        let new: NewJob = serde_json::from_value(json!({
            "work": args["work"], "sources": args["sources"], "target": args["target"],
            "options": args.get("options").filter(|o| !o.is_null()).unwrap_or(&json!({})),
        }))
        .map_err(|e| e.to_string())?;
        if !matches!(new.work, Work::Copy | Work::Move) {
            return Err("Only a copy or a move can be saved.".into());
        }
        if name.is_empty() || name.chars().count() > 80 {
            return Err("Give it a name of up to 80 letters.".into());
        }
        let (roots, target) = self.check(new.work, &new.sources, &new.target)?;
        let mut all = self.kept()?;
        if all.iter().any(|k| Some(k.id) != id && k.name.to_lowercase() == name.to_lowercase()) {
            return Err(format!("Another one is called \"{name}\" already."));
        }
        let sources = roots.into_iter().map(|r| r.from).collect();
        let next = all.iter().map(|k| k.id).max().unwrap_or(0) + 1;
        let one = Kept { id: id.unwrap_or(next), name, work: new.work, sources, target, options: new.options };
        let view = one.view();
        match all.iter_mut().find(|k| k.id == one.id) {
            Some(old) => *old = one,
            None if id.is_some() => return Err("It is not saved any more.".into()),
            None => all.push(one),
        }
        self.keep(&all)?;
        value(view)
    }

    fn saved_start(&self, id: i64) -> Answer {
        let one = self.kept()?.into_iter().find(|k| k.id == id).ok_or("It is not saved any more.")?;
        let there = |p: &Place| p.now().ok_or_else(|| format!("{} is not connected.", p.drive()));
        let sources = one.sources.iter().map(there).collect::<Result<_, _>>()?;
        value(self.create(NewJob { work: one.work, sources, target: there(&one.target)?, options: one.options })?)
    }

    pub(super) fn saved_call(&self, what: &str, args: &Value) -> Answer {
        match what {
            "saved" => value(self.kept()?.iter().map(Kept::view).collect::<Vec<_>>()),
            "saved_set" => self.saved_set(args),
            "saved_start" => self.saved_start(given(args, "id")?),
            "saved_remove" => {
                let id: i64 = given(args, "id")?;
                let mut all = self.kept()?;
                all.retain(|k| k.id != id);
                self.keep(&all)?;
                Ok(Value::Null)
            }
            _ => Err(format!("\"{what}\" is not known.")),
        }
    }
}
