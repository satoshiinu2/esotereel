use super::*;

#[test]
fn poisoned_effects_lock_fails_closed_on_push_and_take() {
    let context = PluginActionContext::new(
        Arc::new(RwLock::new(None)),
        0,
        "std".to_string(),
        false,
        false,
    );
    // ロックを保持したまま panic させて poison させる。
    let effects = Arc::clone(&context.effects);
    let _ = std::thread::spawn(move || {
        let _guard = effects.lock().unwrap();
        panic!("poison effects lock");
    })
    .join();
    assert!(context.push_effect(HostEffect::TogglePlayback).is_err());
    assert!(matches!(
        context.take_effects(),
        Err(EsotereelError::LockPoisoned(_))
    ));
}
