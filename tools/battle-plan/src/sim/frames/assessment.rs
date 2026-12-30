use super::*;

#[repr(u16)]
#[derive(Clone, Copy)]
pub(in crate::sim) enum Flag {
    Spawn,
    Movement,
    Scatter,
    Teleport,
    Wait,
    Fall,
    Displace,
    MultiBlock,
    Blocking,
    Deploy,
    Preplaced,
    Withdraw,
    Redeploy,
    Attack,
    Retaliation,
    Heal,
    Income,
    Window,
    HealSkill,
    NearDamage,
    Penetration,
    Upkeep,
    Aura,
    AuraRoll,
    SkillAutomatic,
    Ammo,
    StopSkill,
    AirDamage,
    AirBlock,
    MassArts,
    PhysicalFactor,
    BlockedDamage,
    PrimaryDamage,
    Aftershock,
    Summon,
    SummonSkill,
    Camouflage,
    Sluggish,
    Afterimage,
    Detonation,
    LastStand,
    Execute,
    Transfer,
    Training,
    HealthAura,
    HealingOverTime,
    ExtraArts,
    ArtsDebuff,
    ElementImmune,
    Necrosis,
    NecrosisBurst,
    ElementDamage,
    Boom,
    Cold,
    Frozen,
    Revive,
    Blast,
    Seal,
    Invisible,
    Refraction,
    HealingTile,
    DefenseTile,
    Infection,
    Vent,
    ForcedExit,
    Strike,
    TimeCharge,
    PeriodicDp,
    BlockCharge,
    SkillBlock,
    SkillHealth,
    Bard,
    Windup,
    Projectile,
    MissingTiming,
    AttackCharge,
    HurtCharge,
    DeploymentSkill,
    Untargetable,
    Liberation,
    Energy,
    ChainDamage,
    ChainHeal,
    MissingJump,
    Invincible,
    Shelter,
    ArtsHeal,
    FortressMelee,
    FortressRanged,
    MissingProjectile,
    DpOnAttack,
    Regeneration,
    Leak,
    Unharmful,
    OptionalTarget,
    NoWaveGate,
    Kill,
    Death,
    SelfHeal,
    Splash,
    AllTargets,
    EnemyMulti,
    EnemyCross,
    EnemySquare,
    EnemyUnblockable,
    EnemyAir,
    EnemyMinBlock,
    EnemyDefense,
    Toggle,
    Proc,
    Dodge,
    ArtsDodge,
    Fast,
    OperatorRegen,
    GeekLoss,
    ResidentCheck,
    ResidentExit,
    MinerEngagement,
    EscortAttack,
    HunterShot,
    HunterReload,
    HunterRefund,
    WaitFragment,
    WaitBase,
    Bind,
    SupportSignal,
    Device,
    Stun,
    Immunity,
    Resistance,
    Grass,
    MeleeBuff,
    AirAura,
    ElementAura,
    FragileAura,
    BlockBonus,
    IdleBonus,
    DeployHeal,
    DeployBlast,
    DamageFloor,
    ArtsFragile,
    Civilian,
    CivilianAim,
    CivilianHit,
    CivilianDeath,
    EnemyEntry,
    HostileShot,
    HostileWindup,
    UnboundEnemyMotion,
    UnboundEnemyShot,
    Barrier,
    BarrierStop,
    BarrierHit,
    BarrierBroken,
    VictoryDelay,
    CurvedShot,
    Patrol,
    Stationary,
    CircleHitbox,
    MissingHitbox,
    Acid,
    Rend,
    FrostAura,
    BombRun,
    BombDash,
    UnboundBomb,
    Gazebo,
    DeployLoss,
    PeriodicDamage,
    DeathBlast,
    Danger,
    DangerLevel,
    Bound,
    NoExit,
    Immortal,
    HitsOnly,
    BornDelay,
    Unlock,
    ScriptedDeploy,
    ScriptedWithdraw,
    BlockedSwitch,
    GroundHitSpawn,
    SynutPulse,
    EnemyFission,
    SummonLifetime,
    EnemyParentLoss,
    Hangar,
    AirRequest,
    DroneApproach,
    DroneArrival,
    DroneBurst,
    DroneCover,
    Erosion,
    ErosionBurst,
    Steering,
    MissingSteering,
    ExtraSteering,
    TargetPoll,
    BlockPoll,
    MapRandom,
    Playback,
    ScaleLimit,
    PreciseCooldown,
    UnboundPlayback,
    Opener,
    OrdinarySkillAttack,
    ShellChange,
    SnowTree,
    WindAttack,
    WindSpeed,
    Highland,
    Reed,
    LoopReturn,
    Corrosion,
    TersiaHeal,
    TersiaCapture,
    TersiaFinish,
    TersiaRevive,
    EnemyEvade,
    DeadSpawn,
    Fragment,
    FragmentArts,
    TersiaOrbit,
    TersiaHit,
    TersiaSwitch,
    TersiaPush,
    TersiaRelease,
    WinterProtection,
    DyegrdStrike,
    DyegrdDecay,
    DramaBlood,
    IceBurst,
    DramaFire,
    DramaDance,
    DramaHalf,
    DramaPenalty,
    PriestessEffect,
    PredefinedReplacement,
    StormTrace,
    StormGrowth,
    StormAura,
    OriginiumMode,
    OriginiumAura,
    Pollution,
    PollutionSpread,
    PollutionDamage,
    PollutionSp,
    DollMissing,
    DollAura,
    Hologram,
    ObstacleBlock,
    ObstacleHit,
    ObstacleBroken,
    ObstacleCue,
    Reroute,
    Crate,
    WithdrawCrate,
    EnemyHeal,
    EnemyRegenAura,
    EnemyMedicPhase,
    DollSwitch,
    DollReturn,
    DollArrival,
    DollAttack,
    DollRegen,
    GuardFlying,
    FlightBlock,
}

#[derive(Default, Clone, Copy)]
pub(in crate::sim) struct Triggered([u64; 5]);

impl Triggered {
    pub(in crate::sim) fn add(&mut self, flag: Flag) {
        self.0[flag as usize / 64] |= 1 << (flag as usize % 64);
    }
    pub(in crate::sim) fn names(self, s: &Stage) -> Vec<String> {
        use Flag::*;
        let mut items = vec!["clock".into(), "dp".into()];
        for (flag, name) in [
            (Spawn, "spawn"),
            (Movement, "movement"),
            (Scatter, "spawn_offset"),
            (Teleport, "teleport"),
            (Wait, "waypoint_wait"),
            (Fall, "tile:tile_hole"),
            (Displace, "push_on_deploy"),
            (MultiBlock, "multiple_block"),
            (Blocking, "blocking"),
            (Deploy, "deploy"),
            (Preplaced, "predefined:CharacterInsts"),
            (Withdraw, "withdraw"),
            (Redeploy, "redeploy"),
            (Attack, "attack"),
            (Retaliation, "enemy_attack"),
            (Heal, "heal"),
            (Income, "skill:income"),
            (Window, "skill:window"),
            (HealSkill, "skill:self_heal"),
            (NearDamage, "near_damage"),
            (Penetration, "fixed_defense_penetration"),
            (Upkeep, "upkeep"),
            (Aura, "deploy_aura"),
            (AuraRoll, "random_aura_target"),
            (SkillAutomatic, "skill:automatic"),
            (Ammo, "skill:ammo"),
            (StopSkill, "skill:cancel"),
            (AirDamage, "air_damage"),
            (AirBlock, "block_air"),
            (MassArts, "mass_arts"),
            (PhysicalFactor, "physical_damage_factor"),
            (BlockedDamage, "blocked_damage"),
            (PrimaryDamage, "primary_damage"),
            (Aftershock, "aftershock"),
            (Summon, "summon"),
            (SummonSkill, "skill:shadow"),
            (Camouflage, "camouflage"),
            (Sluggish, "sluggish"),
            (Afterimage, "afterimage"),
            (Detonation, "afterimage_detonation"),
            (LastStand, "last_stand"),
            (Execute, "skill:execute"),
            (Transfer, "execute_transfer"),
            (Training, "training"),
            (HealthAura, "health_aura"),
            (HealingOverTime, "healing_over_time"),
            (ExtraArts, "extra_arts_proc"),
            (ArtsDebuff, "arts_debuff"),
            (ElementImmune, "enemy_element_immune"),
            (Necrosis, "necrosis"),
            (NecrosisBurst, "necrosis_burst"),
            (ElementDamage, "element_damage"),
            (Boom, "enemy_boom"),
            (Cold, "enemy_cold"),
            (Frozen, "frozen"),
            (Revive, "enemy_revive"),
            (Blast, "enemy_blast"),
            (Seal, "enemy_seal"),
            (Invisible, "enemy_invisible"),
            (Refraction, "enemy_refraction"),
            (HealingTile, "tile:tile_healing"),
            (DefenseTile, "tile:tile_defup"),
            (Infection, "tile:tile_infection"),
            (Vent, "tile:tile_volcano"),
            (ForcedExit, "forced_withdraw"),
            (Strike, "skill:strike"),
            (TimeCharge, "skill:time_charge"),
            (PeriodicDp, "skill:periodic_dp"),
            (BlockCharge, "sp:requires_block"),
            (SkillBlock, "skill:block"),
            (SkillHealth, "skill:max_hp"),
            (Bard, "bard"),
            (Windup, "attack:windup"),
            (Projectile, "attack:projectile"),
            (MissingTiming, "attack:unbound_timing"),
            (AttackCharge, "sp:on_attack"),
            (HurtCharge, "sp:on_hurt"),
            (DeploymentSkill, "skill:on_deploy"),
            (Untargetable, "ally_untargetable"),
            (Liberation, "liberator_ramp"),
            (Energy, "stored_energy"),
            (ChainDamage, "chain_damage"),
            (ChainHeal, "chain_heal"),
            (MissingJump, "chain_unknown_flight"),
            (Invincible, "enemy_invincible"),
            (Shelter, "phalanx_shelter"),
            (ArtsHeal, "heal_from_damage"),
            (FortressMelee, "fortress_melee"),
            (FortressRanged, "fortress_ranged"),
            (MissingProjectile, "attack:unbound_projectile"),
            (DpOnAttack, "skill:attack_dp"),
            (Regeneration, "regeneration"),
            (Leak, "leak"),
            (Unharmful, "unharmful_exit"),
            (OptionalTarget, "non_primary_target"),
            (NoWaveGate, "non_blocking_spawn"),
            (Kill, "kill"),
            (Death, "death"),
            (SelfHeal, "self_heal"),
            (Splash, "splash"),
            (AllTargets, "all_targets"),
            (EnemyMulti, "enemy_multi_target"),
            (EnemyCross, "enemy_cross_splash"),
            (EnemySquare, "enemy_square_splash"),
            (EnemyUnblockable, "enemy_unblockable"),
            (EnemyAir, "enemy_airborne"),
            (EnemyMinBlock, "enemy_min_block"),
            (EnemyDefense, "enemy_lowest_defense_first"),
            (Toggle, "skill:toggle"),
            (Proc, "attack_proc"),
            (Dodge, "physical_dodge"),
            (ArtsDodge, "arts_dodge"),
            (Fast, "speed_above_half"),
            (OperatorRegen, "operator_regeneration"),
            (GeekLoss, "geek_loss"),
            (HunterShot, "hunter_shot"),
            (HunterReload, "hunter_reload"),
            (HunterRefund, "hunter_refund"),
            (WaitFragment, "fragment_wait"),
            (WaitBase, "sandbox:wait_base"),
            (Bind, "bind"),
            (ResidentCheck, "resident_inspection"),
            (ResidentExit, "resident_dp_cap"),
            (Device, "device:emp"),
            (SupportSignal, "device:support_signal"),
            (Stun, "stun"),
            (Immunity, "stun_immune"),
            (Resistance, "status_resist"),
            (Grass, "tile:tile_grass"),
            (MeleeBuff, "deployment_melee_buff"),
            (AirAura, "deployment_air_aura"),
            (ElementAura, "deployment_element_aura"),
            (FragileAura, "fragile_aura"),
            (BlockBonus, "blocked_passive"),
            (IdleBonus, "idle_buff"),
            (DeployHeal, "deployment_heal"),
            (DeployBlast, "deployment_blast"),
            (DamageFloor, "minimum_damage"),
            (ArtsFragile, "arts_fragile"),
            (Civilian, "neutral:civilian"),
            (CivilianAim, "neutral:targeting"),
            (MinerEngagement, "neutral:miner_engagement"),
            (EscortAttack, "neutral:escort_attack"),
            (CivilianHit, "neutral:hit"),
            (CivilianDeath, "neutral:death"),
            (EnemyEntry, "enemy_attack:entry"),
            (HostileShot, "enemy_attack:projectile"),
            (HostileWindup, "enemy_attack:windup"),
            (UnboundEnemyMotion, "enemy_attack:unbound_timing"),
            (UnboundEnemyShot, "enemy_attack:unbound_projectile"),
            (Barrier, "device:roadblock"),
            (BarrierStop, "roadblock:stop"),
            (BarrierHit, "roadblock:hit"),
            (BarrierBroken, "roadblock:destroyed"),
            (VictoryDelay, "clock:last_kill"),
            (CurvedShot, "attack:paracurve"),
            (Patrol, "patrol"),
            (Stationary, "stationary_target"),
            (CircleHitbox, "targeting:circle"),
            (MissingHitbox, "targeting:unbound_hitbox"),
            (Acid, "enemy_acid"),
            (Rend, "enemy_rend"),
            (FrostAura, "enemy_frost_aura"),
            (BombRun, "enemy_bomb_run"),
            (BombDash, "enemy_bomb_dash"),
            (UnboundBomb, "enemy_bomb_unbound"),
            (Gazebo, "tile:tile_gazebo"),
            (DeployLoss, "environment:deploy_damage"),
            (PeriodicDamage, "environment:periodic_damage"),
            (DeathBlast, "environment:legion_aoe_damage_on_dead"),
            (Danger, "environment:legion_mode_enemy_boost"),
            (DangerLevel, "environment:danger_increase"),
            (Bound, "enemy_rooted"),
            (NoExit, "enemy_cannot_exit"),
            (Immortal, "enemy_hp_floor"),
            (HitsOnly, "enemy_one_damage_per_hit"),
            (BornDelay, "enemy_birth_delay"),
            (Unlock, "predefined:CharacterCards"),
            (ScriptedDeploy, "predefined:scripted_placement"),
            (ScriptedWithdraw, "predefined:scripted_withdrawal"),
            (BlockedSwitch, "enemy_melee_override"),
            (GroundHitSpawn, "enemy_summon:synut"),
            (SynutPulse, "enemy_summon:synut_decay"),
            (EnemyFission, "enemy_summon:fractal"),
            (SummonLifetime, "enemy_summon:expiration"),
            (EnemyParentLoss, "enemy_summon:remove_fractals"),
            (Hangar, "enemy_summon:hangar"),
            (AirRequest, "enemy_summon:request_air_support"),
            (DroneApproach, "enemy_summon:drone_flight"),
            (DroneArrival, "enemy_summon:drone_arrival"),
            (DroneBurst, "enemy_summon:drone_burst"),
            (DroneCover, "enemy_summon:drone_cover"),
            (Erosion, "enemy_summon:erosion"),
            (ErosionBurst, "enemy_summon:erosion_burst"),
            (Steering, "movement:steering"),
            (MissingSteering, "movement:missing_steering"),
            (ExtraSteering, "movement:custom_steering"),
            (TargetPoll, "target_search"),
            (BlockPoll, "block_search"),
            (MapRandom, "map_rng"),
            (Playback, "attack:playback"),
            (ScaleLimit, "attack:animation_limit"),
            (PreciseCooldown, "attack:epsilon_cooldown"),
            (UnboundPlayback, "attack:unbound_playback"),
            (Opener, "attack:opener"),
            (OrdinarySkillAttack, "attack:ordinary_skill_timing"),
            (ShellChange, "enemy_summon:drop_shell"),
            (SnowTree, "device:snow_tree"),
            (WindAttack, "device:blower_attack"),
            (WindSpeed, "device:blower_speed"),
            (Highland, "device:highland"),
            (Reed, "tile:reed_camouflage"),
            (LoopReturn, "loop_projectile_return"),
            (Corrosion, "tile:tile_corrosion"),
            (TersiaHeal, "reunion_heal"),
            (TersiaCapture, "reunion_capture"),
            (TersiaFinish, "reunion_finish"),
            (TersiaRevive, "reunion_rebirth"),
            (EnemyEvade, "enemy_evade"),
            (DeadSpawn, "enemy_summon:dead_spawn"),
            (Fragment, "enemy_fragment"),
            (FragmentArts, "enemy_fragment_arts_or_true"),
            (TersiaOrbit, "tersia_orbit"),
            (TersiaHit, "tersia_contact"),
            (TersiaSwitch, "tersia_switch"),
            (TersiaPush, "tersia_push"),
            (TersiaRelease, "tersia_wave_release"),
            (WinterProtection, "enemy_rebirth_invulnerability"),
            (DyegrdStrike, "enemy_dyegrd_strike"),
            (DyegrdDecay, "enemy_dyegrd_decay"),
            (DramaBlood, "enemy_blood"),
            (IceBurst, "enemy_ice_burst"),
            (DramaFire, "enemy_dragon_fire"),
            (DramaDance, "enemy_dance_fire"),
            (DramaHalf, "enemy_drama_half"),
            (DramaPenalty, "enemy_drama_death"),
            (PriestessEffect, "enemy_priestess_effect"),
            (PredefinedReplacement, "predefined:replacement"),
            (StormTrace, "storm_trace"),
            (StormGrowth, "storm_growth"),
            (StormAura, "storm_aura"),
            (OriginiumMode, "enemy_originium_mode"),
            (OriginiumAura, "enemy_originium_aura"),
            (Pollution, "pollution_tile"),
            (PollutionSpread, "pollution_spread"),
            (PollutionDamage, "pollution_damage"),
            (PollutionSp, "pollution_sp"),
            (DollMissing, "doll:unbound_motion"),
            (DollAura, "doll:aura"),
            (Hologram, "doll:hologram"),
            (ObstacleBlock, "obstacle:block"),
            (ObstacleHit, "obstacle:hit"),
            (ObstacleBroken, "obstacle:broken"),
            (ObstacleCue, "obstacle:cue"),
            (Reroute, "obstacle:reroute"),
            (Crate, "obstacle:deploy"),
            (WithdrawCrate, "obstacle:withdraw"),
            (EnemyHeal, "enemy_heal"),
            (EnemyRegenAura, "enemy_regen_aura"),
            (EnemyMedicPhase, "enemy_medic_phase"),
            (DollSwitch, "doll:switch"),
            (DollReturn, "doll:return"),
            (DollArrival, "doll:arrival"),
            (DollAttack, "doll:attack"),
            (DollRegen, "doll:regen"),
            (GuardFlying, "watchman:flying_guard"),
            (FlightBlock, "watchman:extended_block"),
        ] {
            if self.0[flag as usize / 64] & (1 << (flag as usize % 64)) != 0 {
                items.push(name.into());
            }
        }
        if !s.draws.is_empty() {
            items.push("random_spawn_group".into());
        }
        items
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub status: String,
    pub official_match: Option<bool>,
    pub dependencies: Vec<String>,
    pub mechanisms: Vec<String>,
    pub unverified: Vec<String>,
    pub gaps: Vec<String>,
    pub assumptions: Vec<String>,
}

impl Assessment {
    pub fn before_deployment(s: &Stage) -> Self {
        Self::assess(s, BTreeSet::new(), &[], false)
    }

    pub fn new(s: &Stage, w: &World) -> Self {
        let operators = w
            .units
            .iter()
            .map(|u| s.ops[u.pick.op].member.id.clone())
            .collect();
        Self::assess(s, operators, &w.triggered.names(s), false)
    }

    pub(in crate::sim) fn for_plan(
        s: &Stage,
        obs: &Observation,
        actions: &[Deploy],
        outcome: &Outcome,
    ) -> Self {
        let operators = obs
            .committed
            .iter()
            .chain(actions)
            .map(|a| a.operator.clone())
            .collect();
        let corrected = obs.has_current_correction()
            || obs
                .history
                .iter()
                .any(|h| h.dp.is_some() || !h.operator_hp.is_empty() || !h.enemy_hp.is_empty())
            || !obs.disabled.is_empty()
            || !obs.blocked_tiles.is_empty();
        Self::assess(s, operators, &outcome.mechanisms, corrected)
    }

    fn assess(
        s: &Stage,
        operators: BTreeSet<String>,
        triggered: &[String],
        corrected: bool,
    ) -> Self {
        let mut operators = operators;
        operators.extend(s.predeployed.iter().map(|p| s.ops[p.op].member.id.clone()));
        operators.extend(s.reserved.iter().map(|&i| s.ops[i].member.id.clone()));
        let (dependencies, candidates) = coverage::dependencies(s, &operators);
        let mut deps: BTreeSet<_> = dependencies.into_iter().collect();
        let mut actual: BTreeSet<_> = triggered.iter().cloned().collect();
        let mut gaps = BTreeSet::new();
        let mut assumptions = BTreeSet::new();
        if actual.iter().any(|n| n.starts_with("obstacle:")) {
            assumptions.insert("obstacle_block_radius_break_and_reroute_phase_unverified".into());
        }
        if actual.contains("enemy_blast") {
            assumptions.insert("arctic_projectile_first_tick_and_trace_target_unverified".into());
        }
        for site in &s.rules.predefined_devices {
            if !site.hidden
                && let Some(kind @ ("city_barricade" | "relic_controller")) = site.mechanism()
            {
                actual.insert(format!("device:{kind}"));
            }
        }
        if actual.contains("device:city_barricade") {
            assumptions.insert("city_barricade_target_ties_and_block_timing_unverified".into());
            if s.enemies.iter().any(|e| e.abilities.shred.is_some()) {
                gaps.insert("city_barricade_shred_not_simulated".into());
            }
            if s.enemies.iter().any(|e| {
                matches!(
                    e.spawning,
                    Some(crate::stage::enemy::Spawning::GroundHit { .. })
                )
            }) {
                gaps.insert("city_barricade_ground_hit_summon_not_simulated".into());
            }
        }
        if actual.contains("enemy_evade") {
            assumptions.insert("enemy_evade_trigger_and_modifier_order_unverified".into());
        }
        if actual.contains("obstacle:withdraw") {
            assumptions.insert("crate_refund_and_stock_after_removal_unverified".into());
        }
        if actual.iter().any(|n| n.starts_with("doll:")) {
            assumptions.insert("substitute_sp_reset_and_transition_phase_unverified".into());
        }
        if actual.iter().any(|n| n.starts_with("watchman:")) {
            assumptions.insert("flying_block_aura_and_air_contact_unverified".into());
        }
        if actual.contains("enemy_heal")
            || actual.contains("enemy_regen_aura")
            || actual.contains("enemy_medic_phase")
        {
            assumptions.insert("enemy_heal_poll_phase_and_shield_threshold_unverified".into());
        }
        if actual.contains("doll:unbound_motion") {
            gaps.insert("substitute_missing_motion_not_simulated".into());
        }
        if actual.contains("doll:aura") {
            assumptions.insert("substitute_aura_first_contact_and_refresh_unverified".into());
        }
        if s.rules.cap < s.rules.cap_ceiling {
            actual.insert("variable_dp_cap".into());
        }
        if actual.contains("pollution_tile")
            || actual.contains("enemy_originium_mode")
            || actual.contains("enemy_originium_aura")
        {
            assumptions.insert("pollution_transition_and_first_period_unverified".into());
            if actual.contains("summon") {
                assumptions.insert("pollution_summon_targeting_unverified".into());
            }
        }
        if actual.contains("storm_trace")
            || actual.contains("storm_growth")
            || actual.contains("storm_aura")
        {
            assumptions.insert("storm_trace_pickup_growth_and_aura_phase_unverified".into());
        }
        if actual.contains("pollution_sp") {
            assumptions.insert("pollution_sp_fraction_and_skill_reset_unverified".into());
        }
        if actual.contains("attack:playback") {
            assumptions.insert("animation_event_and_cooldown_phase_unverified".into());
        }
        if actual.contains("attack:opener") {
            assumptions.insert("opener_to_attack_transition_and_reset_unverified".into());
        }
        if actual.contains("attack:ordinary_skill_timing") {
            assumptions.insert("skill_inherited_attack_motion_unverified".into());
        }
        if actual.contains("attack:unbound_playback") {
            assumptions.insert("attack_event_scaled_by_speed_only".into());
        }
        if actual.contains("movement:steering") {
            assumptions.insert("movement_obstacle_force_and_rounding_unverified".into());
        }
        if actual.contains("movement:custom_steering") {
            gaps.insert("custom_enemy_steering_not_simulated".into());
        }
        if actual.contains("movement:missing_steering") {
            gaps.insert("missing_enemy_steering".into());
        }
        if actual.contains("target_search") || actual.contains("block_search") {
            assumptions.insert("scan_phase_and_prefab_overrides_unverified".into());
        }
        assumptions.insert(
            match s.identity.spawn_clock {
                crate::SpawnClock::Queue => "fragment_partition_and_preview_timing_unverified",
                crate::SpawnClock::Events => "fragment_and_preview_queue_timing_unverified",
                crate::SpawnClock::Nominal => "nominal_spawn_clock_unverified",
                crate::SpawnClock::Countdown => "countdown_spawn_clock_unverified",
                crate::SpawnClock::CountdownPerSpawn => {
                    "per_spawn_countdown_from_delayed_callbacks_unverified"
                }
            }
            .into(),
        );
        if operators
            .iter()
            .filter_map(|id| s.operator(id).ok())
            .filter(|op| op.traits.bard.is_some())
            .nth(1)
            .is_some()
        {
            gaps.insert("multiple_bard_overlap_unresolved".into());
        }
        if actual.contains("bard") {
            assumptions.insert("inspiration_rounding_and_recovery_phase_unverified".into());
        }
        if actual.contains("sp:on_attack")
            || actual.contains("sp:on_hurt")
            || actual.contains("skill:on_deploy")
        {
            assumptions.insert("event_charge_and_activation_phase_unverified".into());
        }
        if s.waves
            .iter()
            .take(s.waves.len().saturating_sub(1))
            .any(|w| {
                w.spawns
                    .iter()
                    .any(|a| a.gate && s.enemies[a.enemy].not_count)
            })
        {
            assumptions.insert("nonprimary_wave_gate_unverified".into());
        }
        if actual.contains("health_aura") && actual.contains("summon") {
            gaps.insert("health_aura_on_summons_unresolved".into());
        }
        if actual.contains("device:support_signal") {
            assumptions.insert("support_signal_activation_and_preplaced_slots_unverified".into());
            assumptions
                .insert("support_signal_shared_card_withdraw_and_recovery_unverified".into());
        }
        if actual.contains("device:emp") {
            gaps.insert("device_emp_damage_and_lifecycle_unverified".into());
        }
        if actual.contains("block_air") {
            assumptions.insert("air_block_range_and_flight_transition_unverified".into());
        }
        if actual.contains("mass_arts") || actual.contains("physical_damage_factor") {
            assumptions.insert("impact_panel_and_modifier_rounding_unverified".into());
        }
        if actual.contains("multiple_block") {
            assumptions.insert("multi_block_spacing_unverified".into());
        }
        if actual.contains("tile:tile_infection") {
            assumptions.insert("infection_first_tick_and_refresh_unverified".into());
        }
        if actual.contains("tile:tile_volcano") {
            assumptions.insert("vent_first_tick_and_distribution_unverified".into());
        }
        if ["attack", "heal", "enemy_attack"]
            .iter()
            .any(|key| actual.contains(*key))
        {
            assumptions.insert("attack_windup_and_first_hit_unverified".into());
            assumptions.insert("attack_interval_rounding_unverified".into());
            assumptions.insert("fractional_hp_precision_and_stat_rounding_unverified".into());
            assumptions.insert("projectile_travel_time_unverified".into());
        }
        if actual.contains("deploy_aura") {
            assumptions.insert("random_aura_timing_and_targeting_unverified".into());
        }
        if actual.contains("deployment_blast") {
            assumptions.insert("blast_hitbox_and_fragile_order_unverified".into());
        }
        if [
            "deployment_air_aura",
            "deployment_element_aura",
            "fragile_aura",
            "arts_fragile",
        ]
        .iter()
        .any(|key| actual.contains(*key))
        {
            assumptions
                .insert("vulnerability_rounding_application_and_expiration_unverified".into());
        }
        if actual.iter().any(|k| k.starts_with("enemy_summon:")) {
            assumptions.insert("summon_scatter_and_attachment_tick_unverified".into());
            assumptions.insert("summon_target_counter_and_finish_unverified".into());
        }
        if actual.contains("enemy_summon:fractal") {
            assumptions.insert("fractal_cleanup_and_trigger_phase_unverified".into());
        }
        if actual.contains("enemy_summon:erosion") {
            assumptions.insert("erosion_resistance_and_break_phase_unverified".into());
        }
        if actual.contains("enemy_summon:drone_burst") {
            assumptions.insert("drone_second_shot_target_and_splash_timing_unverified".into());
        }
        if actual.contains("deployment_heal") && actual.contains("summon") {
            gaps.insert("deployment_heal_on_summons_unresolved".into());
        }
        if actual.contains("liberator_ramp") {
            assumptions.insert("liberator_stack_and_reset_phase_unverified".into());
        }
        if actual.contains("stored_energy") {
            assumptions.insert("mystic_charge_and_release_phase_unverified".into());
            assumptions.insert("mystic_extra_projectile_targets_unverified".into());
        }
        if actual.contains("chain_unknown_flight") {
            gaps.insert("chain_jump_without_projectile_data".into());
        }
        if actual.contains("chain_damage") {
            assumptions.insert("chain_damage_hitbox_and_reselection_unverified".into());
        }
        if actual.contains("chain_heal") {
            assumptions.insert("chain_heal_priority_and_reselection_unverified".into());
        }
        if actual.contains("device:roadblock") {
            assumptions.insert("roadblock_collision_and_destruction_order_unverified".into());
        }
        if actual.contains("roadblock:hit") {
            assumptions.insert("roadblock_target_priority_and_splash_unverified".into());
            if operators
                .iter()
                .filter_map(|id| s.operator_index(id))
                .any(|i| {
                    let traits = &s.ops[i].traits;
                    traits.drone.is_some()
                        || traits.afterimage.is_some()
                        || traits.arts_debuff.is_some()
                        || traits.necrosis_ratio > 0.
                        || traits.deploy.arts_fragile.is_some()
                })
            {
                gaps.insert("roadblock_secondary_attack_effects_unresolved".into());
            }
        }
        if actual.contains("resident_inspection") {
            assumptions.insert("resident_block_timer_and_release_order_unverified".into());
            gaps.insert("resident_keep_revealed_tile_not_simulated".into());
        }
        if s.waves
            .iter()
            .any(|w| w.spawns.iter().any(|a| a.block_fragment))
        {
            assumptions.insert("blocked_fragment_release_frame_unverified".into());
        }
        if actual.contains("sandbox:wait_base") {
            assumptions
                .insert("sandbox_placement_callback_and_fragment_release_order_unverified".into());
        }
        if actual.contains("hunter_shot") || actual.contains("hunter_reload") {
            assumptions.insert("hunter_spell_end_reload_and_interruption_order_unverified".into());
        }
        if actual.contains("geek_loss") {
            assumptions.insert("geek_first_tick_and_simultaneous_heal_order_unverified".into());
        }
        if actual.contains("loop_projectile_return") {
            assumptions.insert("loop_projectile_return_phase_and_lost_target_unverified".into());
        }
        if actual.contains("clock:last_kill") {
            assumptions.insert("final_kill_countdown_and_active_rules_unverified".into());
        }
        if actual.contains("neutral:miner_engagement") {
            assumptions.insert("miner_scan_phase_and_simultaneous_contacts_unverified".into());
        }
        if actual.contains("neutral:escort_attack") {
            assumptions.insert("escort_target_priority_and_windup_unverified".into());
        }
        if actual.contains("neutral:civilian") {
            assumptions.insert("civilian_motion_targeting_and_exit_order_unverified".into());
        }
        if actual.contains("enemy_attack:unbound_timing") {
            gaps.insert("enemy_attack_without_motion_data".into());
        }
        if actual.contains("enemy_attack:unbound_projectile") {
            gaps.insert("enemy_projectile_travel_unresolved".into());
        }
        if actual.contains("enemy_attack:windup") {
            assumptions.insert("enemy_movement_pause_and_interrupt_timing_unverified".into());
        }
        if actual.contains("enemy_attack:projectile") {
            assumptions.insert("enemy_projectile_origin_and_tracking_unverified".into());
        }
        if actual.contains("targeting:circle") {
            assumptions.insert("hitbox_boundary_and_skill_filter_unverified".into());
        }
        if actual.contains("enemy_birth_delay") {
            assumptions.insert("birth_delay_state_and_motion_transition_unverified".into());
        }
        if actual.contains("targeting:unbound_hitbox") {
            assumptions.insert("enemy_center_fallback_without_hitbox".into());
        }
        if actual.contains("attack:windup") {
            assumptions.insert("default_skin_animation_scale_and_interrupts_unverified".into());
        }
        if actual.contains("attack:paracurve") {
            assumptions.insert("parabola_duration_and_tracking_unverified".into());
        }
        if actual.contains("attack:projectile") {
            assumptions.insert("projectile_origin_tracking_and_impact_phase_unverified".into());
        }
        if actual.contains("attack:unbound_timing") {
            assumptions.insert("fallback_immediate_attack_without_motion_data".into());
        }
        if actual.contains("attack:unbound_projectile") {
            gaps.insert("projectile_travel_unresolved".into());
        }
        if actual.contains("heal_from_damage") {
            assumptions.insert("incantation_overkill_rounding_and_multihit_unverified".into());
        }
        if actual.contains("fortress_ranged") {
            assumptions.insert("fortress_splash_radius_unverified".into());
        }
        if actual.contains("aftershock") {
            assumptions.insert("aftershock_timing_unverified".into());
        }
        if actual.contains("summon") {
            assumptions.insert("summon_spawn_frame_and_aura_range_unverified".into());
            assumptions.insert("summon_order_and_splash_targeting_unverified".into());
        }
        if actual.contains("skill:execute") {
            assumptions.insert("execute_threshold_and_chain_order_unverified".into());
        }
        if actual.contains("necrosis") {
            assumptions.insert("necrosis_trigger_order_and_precision_unverified".into());
        }
        if actual.contains("enemy_acid") || actual.contains("enemy_rend") {
            assumptions.insert("defense_stack_dodge_and_mixed_strength_order_unverified".into());
        }
        if actual.contains("environment:legion_mode_enemy_boost") {
            assumptions.insert("danger_rate_modifiers_and_hp_rounding_unverified".into());
            assumptions.insert("danger_progression_intermission_and_wave_phase_unverified".into());
        }
        if actual.contains("environment:deploy_damage") {
            assumptions.insert("deployment_loss_phase_and_rounding_unverified".into());
            if actual.contains("summon") {
                gaps.insert("deployment_loss_on_summons_not_simulated".into());
            }
        }
        if actual.contains("environment:periodic_damage") {
            assumptions.insert("periodic_damage_first_tick_and_target_filter_unverified".into());
        }
        if actual.contains("environment:legion_aoe_damage_on_dead") {
            assumptions
                .insert("death_blast_attack_snapshot_and_resolution_order_unverified".into());
        }
        if actual.contains("enemy_frost_aura") {
            assumptions.insert("aura_boundary_and_attack_speed_resampling_unverified".into());
            if actual.contains("summon") {
                gaps.insert("frost_aura_on_summons_not_simulated".into());
            }
        }
        if actual.contains("enemy_bomb_run") {
            assumptions.insert("bomb_trigger_drop_interrupt_and_dash_timing_unverified".into());
        }
        if actual.contains("enemy_bomb_unbound") {
            gaps.insert("missing_bomb_flight_and_animation".into());
        }
        if actual.contains("enemy_boom") {
            assumptions.insert("death_explosion_timing_and_radius_unverified".into());
        }
        if actual.contains("enemy_cold") {
            assumptions.insert("cold_stacking_and_freeze_expiration_unverified".into());
        }
        if actual.contains("necrosis_burst") {
            assumptions.insert("necrosis_first_tick_and_expiration_unverified".into());
        }
        if actual.contains("arts_debuff") || actual.contains("extra_arts_proc") {
            assumptions.insert("arts_debuff_and_extra_hit_order_unverified".into());
        }
        if actual.contains("healing_over_time") {
            assumptions.insert("healing_over_time_refresh_phase_unverified".into());
        }
        if actual.contains("last_stand") {
            assumptions.insert("last_stand_trigger_frame_unverified".into());
        }
        if [
            "skill:shadow",
            "afterimage",
            "execute_transfer",
            "extra_arts_proc",
            "attack_proc",
            "physical_dodge",
            "arts_dodge",
            "random_aura_target",
            "enemy_seal",
            "enemy_evade",
            "enemy_summon:dead_spawn",
        ]
        .iter()
        .any(|key| actual.contains(*key))
        {
            assumptions.insert("combat_rng_consumption_and_prd_unverified".into());
        }
        for device in s.rules.devices.values() {
            deps.insert(format!("token:{}", device.id));
            deps.insert(format!("skill:{}", device.skill_id));
        }
        for warning in &s.warnings {
            match warning.as_str() {
                "selected_skill_not_simulated" => continue,
                "unsupported_roster_members_omitted" if !s.fixed_roster => continue,
                "normalized_forbidden_tile_delimiter" | "optional_modifiers_unselected" => {}
                "handbook_block_inference"
                | "fixed_roster_from_stage"
                | "predefined_action_timing_unverified"
                | "support_signal_branch_timing_unverified"
                | "predefined_visibility_by_alias_unverified"
                | "predeployed_timing_and_slots_unverified"
                | "predeployed_cost_unverified"
                | "local_weighted_rng_unverified"
                | "rogue_retained_choices_and_mimics_unverified"
                | "rogue_bad_box_branches_inactive_trial"
                | "shared_or_unanchored_random_pack_unverified"
                | "waypoint_arrival_radius_unverified"
                | "hidden_repeated_waypoint_timing_unverified"
                | "hidden_exit_timing_unverified"
                | "stationary_exit_timing_unverified"
                | "patrol_target_priority_unverified"
                | "patrol_interleaved_commands_unverified"
                | "diagonal_path_selection_unverified"
                | "spawn_offset_distribution_unverified"
                | "unseeded_spawn_offset_centered"
                | "hypothetical_map_seed_override"
                | "hypothetical_random_variant"
                | "bonus_targets_required_for_perfect" => {
                    assumptions.insert(warning.clone());
                }
                _ if !warning.is_ascii() && !warning.contains(':') => {
                    assumptions.insert(warning.clone());
                }
                _ => {
                    gaps.insert(warning.clone());
                }
            }
        }
        for id in &operators {
            for op in s.operator_instances(id) {
                if actual.contains("enemy_airborne")
                    && matches!(op.kind.as_str(), "stalker" | "reaperrange" | "blessing")
                {
                    assumptions.insert(format!("{}:air_targeting_unverified", op.kind));
                }
                for gap in &op.gaps {
                    gaps.insert(format!("operator:{id}:{gap}"));
                }
                if op.member.skill_level.is_some_and(|n| n > 0)
                    && op.skill.is_none()
                    && op.income.is_none()
                {
                    gaps.insert(format!("operator:{id}:selected_skill_not_simulated"));
                }
            }
        }
        for candidate in candidates {
            if candidate.starts_with("archetype:")
                || candidate.starts_with("rune:") && gaps.is_empty()
            {
                actual.insert(candidate);
            }
        }
        if s.max_base {
            assumptions.insert("max_base_roster".into());
        }
        if corrected {
            gaps.insert("observed_state_or_constraints".into());
        }
        if s.identity.battle_seed.is_none() {
            assumptions.insert("unbound_battle_seed".into());
        }
        let mechanisms: Vec<_> = actual.into_iter().collect();
        Self {
            status: if gaps.is_empty() {
                "trial"
            } else {
                "incomplete"
            }
            .into(),
            official_match: None,
            dependencies: deps.into_iter().collect(),
            unverified: mechanisms.clone(),
            mechanisms,
            gaps: gaps.into_iter().collect(),
            assumptions: assumptions.into_iter().collect(),
        }
    }
}
