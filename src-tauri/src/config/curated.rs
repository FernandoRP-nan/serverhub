//! Etiquetas y categorías curadas en español. Lo que no esté aquí se deduce de los
//! comentarios del propio fichero (etiqueta) o de reglas por prefijo (categoría).

use std::collections::HashMap;
use std::sync::OnceLock;

pub type Table = &'static [(&'static str, &'static str, &'static str)];

pub const INI_SECTIONS: &[(&str, &str)] = &[
    ("general", "General"),
    ("players", "Jugadores y cuentas"),
    ("pvp", "PvP y seguridad"),
    ("safehouse", "Refugios y facciones"),
    ("net", "Red y puertos"),
    ("mods", "Mods y mapa"),
    ("save", "Guardado y respaldos"),
    ("chat", "Chat y Discord"),
    ("anticheat", "Anti-trampas"),
    ("admin", "Administración y RCON"),
    ("rules", "Reglas del mundo"),
];

pub const LUA_SECTIONS: &[(&str, &str)] = &[
    ("zombies", "Zombis"),
    ("lore", "Comportamiento zombi"),
    ("zconf", "Población de zombis"),
    ("time", "Tiempo y fecha"),
    ("utilities", "Servicios (agua y luz)"),
    ("loot", "Botín"),
    ("nature", "Naturaleza y clima"),
    ("character", "Personaje y experiencia"),
    ("xp", "Multiplicadores de XP"),
    ("combat", "Combate y salud"),
    ("vehicles", "Vehículos"),
    ("farm", "Granja y animales"),
    ("world", "Mundo y eventos"),
    ("map", "Mapa"),
];

/// (clave, categoría, etiqueta)
pub const INI: Table = &[
    ("PVP", "pvp", "PvP"),
    ("PVPLogToolChat", "admin", "Registrar PvP en el chat de admin"),
    ("PVPLogToolFile", "admin", "Registrar PvP en un archivo"),
    ("PauseEmpty", "general", "Pausar sin jugadores"),
    ("GlobalChat", "chat", "Chat global (/all)"),
    ("ChatStreams", "chat", "Canales de chat"),
    ("Open", "players", "Abierto (sin lista blanca)"),
    ("ServerWelcomeMessage", "general", "Mensaje de bienvenida"),
    ("DisplayUserName", "players", "Nombre sobre el personaje"),
    ("ShowFirstAndLastName", "players", "Mostrar nombre y apellido"),
    ("UsernameDisguises", "players", "Disfraces ocultan el nombre"),
    ("HideDisguisedUserName", "players", "Ocultar nombre con disfraz"),
    ("SwitchZombiesOwnershipEachUpdate", "net", "Rotar propiedad de zombis"),
    ("SpawnPoint", "players", "Punto de aparición fijo"),
    ("SafetySystem", "pvp", "Sistema de seguridad PvP"),
    ("ShowSafety", "pvp", "Calavera sobre jugadores en PvP"),
    ("SafetyToggleTimer", "pvp", "Tiempo para cambiar de modo PvP"),
    ("SafetyCooldownTimer", "pvp", "Espera entre cambios de PvP"),
    ("SafetyDisconnectDelay", "pvp", "Retardo al desconectar en PvP"),
    ("SpawnItems", "players", "Objetos iniciales"),
    ("DefaultPort", "net", "Puerto principal"),
    ("UDPPort", "net", "Puerto UDP"),
    ("ResetID", "admin", "ID de reinicio"),
    ("Mods", "mods", "Mods"),
    ("Map", "mods", "Mapa"),
    ("DoLuaChecksum", "anticheat", "Verificar archivos Lua del cliente"),
    ("DenyLoginOnOverloadedServer", "net", "Rechazar entradas si está saturado"),
    ("Public", "general", "Visible en la lista pública"),
    ("PublicName", "general", "Nombre del servidor"),
    ("PublicDescription", "general", "Descripción"),
    ("MaxPlayers", "general", "Jugadores máximos"),
    ("PingLimit", "net", "Límite de ping (ms)"),
    ("SafehousePreventsLootRespawn", "safehouse", "Refugios bloquean reaparición de botín"),
    ("DropOffWhiteListAfterDeath", "players", "Quitar de la lista blanca al morir"),
    ("NoFire", "rules", "Desactivar el fuego"),
    ("AnnounceDeath", "players", "Anunciar muertes"),
    ("AnnounceAnimalDeath", "players", "Anunciar muertes de animales"),
    ("SaveWorldEveryMinutes", "save", "Guardar el mundo cada (min)"),
    ("PlayerSafehouse", "safehouse", "Jugadores reclaman refugios"),
    ("AdminSafehouse", "safehouse", "Solo admins reclaman refugios"),
    ("SafehouseAllowTrepass", "safehouse", "Entrar sin invitación"),
    ("SafehouseAllowFire", "safehouse", "Fuego daña refugios"),
    ("SafehouseAllowLoot", "safehouse", "Llevarse objetos de refugios"),
    ("SafehouseAllowRespawn", "safehouse", "Reaparecer en el refugio"),
    ("SafehouseDaySurvivedToClaim", "safehouse", "Días para reclamar refugio"),
    ("SafeHouseRemovalTime", "safehouse", "Horas para perder refugio abandonado"),
    ("SafehouseAllowNonResidential", "safehouse", "Refugios no residenciales"),
    ("SafehouseDisableDisguises", "safehouse", "Sin disfraces en refugios"),
    ("MaxSafezoneSize", "safehouse", "Tamaño máx. de zona segura"),
    ("AllowDestructionBySledgehammer", "rules", "Destruir con mazo"),
    ("SledgehammerOnlyInSafehouse", "rules", "Mazo solo en refugios"),
    ("War", "pvp", "Guerras entre facciones"),
    ("WarStartDelay", "pvp", "Retardo de inicio de guerra (s)"),
    ("WarDuration", "pvp", "Duración de guerra (s)"),
    ("WarSafehouseHitPoints", "pvp", "Vida del refugio en guerra"),
    ("ServerPlayerID", "admin", "ID de jugador del servidor"),
    ("RCONPort", "admin", "Puerto RCON"),
    ("RCONPassword", "admin", "Contraseña RCON"),
    ("DiscordEnable", "chat", "Discord activado"),
    ("DiscordToken", "chat", "Token del bot de Discord"),
    ("DiscordChatChannel", "chat", "Canal de chat"),
    ("DiscordLogChannel", "chat", "Canal de registros"),
    ("DiscordCommandChannel", "chat", "Canal de comandos"),
    ("WebhookAddress", "chat", "Dirección del webhook"),
    ("Password", "general", "Contraseña del servidor"),
    ("MaxAccountsPerUser", "players", "Cuentas máx. por usuario"),
    ("AllowCoop", "players", "Permitir cooperativo local"),
    ("SleepAllowed", "players", "Permitir dormir"),
    ("SleepNeeded", "players", "Dormir es necesario"),
    ("KnockedDownAllowed", "pvp", "Permitir derribos"),
    ("SneakModeHideFromOtherPlayers", "players", "Sigilo oculta de otros jugadores"),
    ("UltraSpeedDoesnotAffectToAnimals", "rules", "Ultravelocidad no afecta a animales"),
    ("WorkshopItems", "mods", "Elementos del Workshop"),
    ("SteamScoreboard", "net", "Marcador de Steam"),
    ("SteamVAC", "anticheat", "Steam VAC"),
    ("UPnP", "net", "UPnP (abrir puertos solo)"),
    ("VoiceEnable", "chat", "Chat de voz"),
    ("VoiceMinDistance", "chat", "Distancia mín. de voz"),
    ("VoiceMaxDistance", "chat", "Distancia máx. de voz"),
    ("Voice3D", "chat", "Voz 3D"),
    ("SpeedLimit", "anticheat", "Límite de velocidad"),
    ("LoginQueueEnabled", "net", "Cola de entrada"),
    ("LoginQueueConnectTimeout", "net", "Tiempo de espera en cola (s)"),
    ("PlayerRespawnWithSelf", "players", "Reaparecer donde moriste"),
    ("PlayerRespawnWithOther", "players", "Reaparecer junto a otro jugador"),
    ("FastForwardMultiplier", "rules", "Multiplicador de avance rápido"),
    ("DisableSafehouseWhenOwnerConnected", "safehouse", "Sin protección con el dueño conectado"),
    ("Faction", "safehouse", "Facciones"),
    ("FactionDaySurvivedToCreate", "safehouse", "Días para crear una facción"),
    ("FactionPlayersRequiredForTag", "safehouse", "Jugadores para la etiqueta de facción"),
    ("DisableRadioStaff", "chat", "Sin radio: staff"),
    ("DisableRadioAdmin", "chat", "Sin radio: admins"),
    ("DisableRadioGM", "chat", "Sin radio: GM"),
    ("DisableRadioOverseer", "chat", "Sin radio: supervisores"),
    ("DisableRadioModerator", "chat", "Sin radio: moderadores"),
    ("DisableRadioInvisible", "chat", "Sin radio: invisibles"),
    ("ClientCommandFilter", "admin", "Filtro de comandos del registro"),
    ("ClientActionLogs", "admin", "Acciones registradas"),
    ("PerkLogs", "admin", "Registrar habilidades"),
    ("ItemNumbersLimitPerContainer", "rules", "Límite de objetos por contenedor"),
    ("BloodSplatLifespanDays", "rules", "Días de las manchas de sangre"),
    ("AllowNonAsciiUsername", "players", "Permitir nombres no ASCII"),
    ("BanKickGlobalSound", "rules", "Sonido global al expulsar"),
    ("RemovePlayerCorpsesOnCorpseRemoval", "rules", "Quitar cadáveres de jugadores"),
    ("TrashDeleteAll", "rules", "Basura borra todo"),
    ("PVPMeleeWhileHitReaction", "pvp", "Golpear cuerpo a cuerpo durante reacción"),
    ("MouseOverToSeeDisplayName", "players", "Nombre al pasar el ratón"),
    ("HidePlayersBehindYou", "players", "Ocultar jugadores a tu espalda"),
    ("PVPMeleeDamageModifier", "pvp", "Daño PvP cuerpo a cuerpo (%)"),
    ("PVPFirearmDamageModifier", "pvp", "Daño PvP con armas de fuego (%)"),
    ("CarEngineAttractionModifier", "rules", "Ruido de motores"),
    ("PlayerBumpPlayer", "pvp", "Choques entre jugadores"),
    ("MapRemotePlayerVisibility", "players", "Jugadores en el mapa"),
    ("BackupsCount", "save", "Copias de seguridad a conservar"),
    ("BackupsOnStart", "save", "Copia al iniciar"),
    ("BackupsOnVersionChange", "save", "Copia al cambiar de versión"),
    ("BackupsPeriod", "save", "Copia cada (min)"),
    ("DisableVehicleTowing", "rules", "Sin remolque de vehículos"),
    ("DisableTrailerTowing", "rules", "Sin remolques"),
    ("DisableBurntTowing", "rules", "Sin remolcar quemados"),
    ("BadWordListFile", "chat", "Archivo de palabras prohibidas"),
    ("GoodWordListFile", "chat", "Archivo de palabras permitidas"),
    ("BadWordPolicy", "chat", "Castigo por palabras prohibidas"),
    ("BadWordReplacement", "chat", "Reemplazo de palabra prohibida"),
    ("AntiCheatSafety", "anticheat", "Seguridad PvP"),
    ("AntiCheatSpeed", "anticheat", "Velocidad"),
    ("AntiCheatNoClip", "anticheat", "Atravesar paredes"),
    ("AntiCheatHit", "anticheat", "Golpes"),
    ("AntiCheatPacketException", "anticheat", "Excepciones de paquetes"),
    ("AntiCheatPacketRate", "anticheat", "Frecuencia de paquetes"),
    ("AntiCheatPermission", "anticheat", "Permisos"),
    ("AntiCheatXP", "anticheat", "Experiencia"),
    ("AntiCheatSafeHouse", "anticheat", "Refugios"),
    ("AntiCheatPlayer", "anticheat", "Jugador"),
    ("AntiCheatChecksum", "anticheat", "Verificación de archivos"),
    ("MultiplayerStatisticsPeriod", "net", "Periodo de estadísticas (s)"),
    ("DisableScoreboard", "players", "Desactivar lista de jugadores"),
    ("HideAdminsInPlayerList", "players", "Ocultar admins en la lista"),
    ("MaxPacketsPerSecond", "anticheat", "Paquetes máx. por segundo"),
    ("ShowCoordinates", "players", "Mostrar coordenadas"),
    ("Seed", "rules", "Semilla del mundo"),
    ("UsePhysicsHitReaction", "rules", "Reacción física a golpes"),
    ("ChatMessageCharacterLimit", "chat", "Límite de caracteres por mensaje"),
    ("ChatMessageSlowModeTime", "chat", "Modo lento del chat (s)"),
    ("server_browser_announced_ip", "net", "IP anunciada del servidor"),
];

/// (ruta, categoría, etiqueta)
pub const LUA: Table = &[
    ("Zombies", "zombies", "Cantidad de zombis"),
    ("Distribution", "zombies", "Distribución"),
    ("ZombieVoronoiNoise", "zombies", "Distribución irregular"),
    ("ZombieRespawn", "zombies", "Reaparición de zombis"),
    ("ZombieMigrate", "zombies", "Migración de zombis"),
    ("DayLength", "time", "Duración del día"),
    ("StartYear", "time", "Año de inicio"),
    ("StartMonth", "time", "Mes de inicio"),
    ("StartDay", "time", "Día de inicio"),
    ("StartTime", "time", "Hora de inicio"),
    ("DayNightCycle", "time", "Ciclo día/noche"),
    ("ClimateCycle", "nature", "Ciclo del clima"),
    ("FogCycle", "nature", "Ciclo de niebla"),
    ("WaterShut", "utilities", "Corte de agua"),
    ("ElecShut", "utilities", "Corte de electricidad"),
    ("AlarmDecay", "utilities", "Batería de las alarmas"),
    ("WaterShutModifier", "utilities", "Corte de agua (días exactos)"),
    ("ElecShutModifier", "utilities", "Corte de luz (días exactos)"),
    ("AlarmDecayModifier", "utilities", "Batería de alarmas (días exactos)"),
    ("FoodLootNew", "loot", "Comida"),
    ("LiteratureLootNew", "loot", "Literatura"),
    ("SkillBookLoot", "loot", "Libros de habilidad"),
    ("RecipeResourceLoot", "loot", "Recursos de recetas"),
    ("MedicalLootNew", "loot", "Médico"),
    ("SurvivalGearsLootNew", "loot", "Equipo de supervivencia"),
    ("CannedFoodLootNew", "loot", "Comida enlatada"),
    ("WeaponLootNew", "loot", "Armas cuerpo a cuerpo"),
    ("RangedWeaponLootNew", "loot", "Armas a distancia"),
    ("AmmoLootNew", "loot", "Munición"),
    ("MechanicsLootNew", "loot", "Mecánica"),
    ("OtherLootNew", "loot", "Otros objetos"),
    ("ClothingLootNew", "loot", "Ropa"),
    ("ContainerLootNew", "loot", "Mochilas y contenedores"),
    ("KeyLootNew", "loot", "Llaves"),
    ("MediaLootNew", "loot", "Multimedia"),
    ("MementoLootNew", "loot", "Recuerdos"),
    ("CookwareLootNew", "loot", "Utensilios de cocina"),
    ("MaterialLootNew", "loot", "Materiales"),
    ("FarmingLootNew", "loot", "Agricultura"),
    ("ToolLootNew", "loot", "Herramientas"),
    ("RollsMultiplier", "loot", "Multiplicador de tiradas"),
    ("LootItemRemovalList", "loot", "Objetos de botín excluidos"),
    ("RemoveStoryLoot", "loot", "Quitar botín de historias"),
    ("RemoveZombieLoot", "loot", "Quitar botín de zombis"),
    ("ZombiePopLootEffect", "loot", "Más botín con más zombis"),
    ("InsaneLootFactor", "loot", "Factor: insano"),
    ("ExtremeLootFactor", "loot", "Factor: extremo"),
    ("RareLootFactor", "loot", "Factor: raro"),
    ("NormalLootFactor", "loot", "Factor: normal"),
    ("CommonLootFactor", "loot", "Factor: común"),
    ("AbundantLootFactor", "loot", "Factor: abundante"),
    ("Temperature", "nature", "Temperatura"),
    ("Rain", "nature", "Lluvia"),
    ("ErosionSpeed", "nature", "Velocidad de erosión"),
    ("ErosionDays", "nature", "Erosión personalizada (días)"),
    ("Farming", "farm", "Velocidad de cultivo"),
    ("CompostTime", "farm", "Tiempo de compostaje"),
    ("StatsDecrease", "character", "Ritmo de hambre y cansancio"),
    ("NatureAbundance", "nature", "Abundancia de recolección"),
    ("Alarm", "world", "Alarmas en casas"),
    ("LockedHouses", "world", "Casas cerradas"),
    ("StarterKit", "character", "Kit inicial"),
    ("Nutrition", "character", "Nutrición"),
    ("FoodRotSpeed", "nature", "Podredumbre de la comida"),
    ("FridgeFactor", "nature", "Eficacia del frigorífico"),
    ("SeenHoursPreventLootRespawn", "loot", "Horas sin ver para reaparecer botín"),
    ("HoursForLootRespawn", "loot", "Horas para reaparición de botín"),
    ("MaxItemsForLootRespawn", "loot", "Objetos máx. para reaparición"),
    ("ConstructionPreventsLootRespawn", "loot", "Construir bloquea reaparición"),
    ("WorldItemRemovalList", "loot", "Objetos del suelo a eliminar"),
    ("HoursForWorldItemRemoval", "loot", "Horas hasta eliminar objetos del suelo"),
    ("ItemRemovalListBlacklistToggle", "loot", "Invertir lista de eliminación"),
    ("TimeSinceApo", "nature", "Tiempo desde el apocalipsis"),
    ("PlantResilience", "farm", "Resistencia de plantas"),
    ("PlantAbundance", "farm", "Producción de plantas"),
    ("EndRegen", "character", "Recuperación de resistencia"),
    ("Helicopter", "world", "Helicóptero"),
    ("MetaEvent", "world", "Sonidos lejanos"),
    ("SleepingEvent", "world", "Eventos al dormir"),
    ("GeneratorFuelConsumption", "utilities", "Consumo de generadores"),
    ("GeneratorSpawning", "utilities", "Generadores en el mapa"),
    ("AnnotatedMapChance", "loot", "Mapas anotados"),
    ("CharacterFreePoints", "character", "Puntos gratis de personaje"),
    ("ConstructionBonusPoints", "world", "Resistencia de construcciones"),
    ("NightDarkness", "nature", "Oscuridad nocturna"),
    ("NightLength", "nature", "Duración de la noche"),
    ("BoneFracture", "combat", "Fracturas óseas"),
    ("InjurySeverity", "combat", "Gravedad de heridas"),
    ("HoursForCorpseRemoval", "world", "Horas para quitar cadáveres"),
    ("DecayingCorpseHealthImpact", "combat", "Impacto de cadáveres en la salud"),
    ("ZombieHealthImpact", "combat", "Impacto de zombis vivos en la salud"),
    ("BloodLevel", "world", "Cantidad de sangre"),
    ("ClothingDegradation", "character", "Desgaste de la ropa"),
    ("FireSpread", "world", "Propagación del fuego"),
    ("DaysForRottenFoodRemoval", "world", "Días para quitar comida podrida"),
    ("AllowExteriorGenerator", "utilities", "Generadores en exteriores"),
    ("MaxFogIntensity", "nature", "Intensidad máx. de niebla"),
    ("MaxRainFxIntensity", "nature", "Intensidad máx. de lluvia"),
    ("EnableSnowOnGround", "nature", "Nieve en el suelo"),
    ("AttackBlockMovements", "combat", "Atacar bloquea el movimiento"),
    ("SurvivorHouseChance", "world", "Refugios de supervivientes"),
    ("VehicleStoryChance", "world", "Historias en carretera"),
    ("ZoneStoryChance", "world", "Historias por zona"),
    ("AllClothesUnlocked", "character", "Toda la ropa disponible"),
    ("EnableTaintedWaterText", "utilities", "Aviso de agua contaminada"),
    ("EnableVehicles", "vehicles", "Vehículos activados"),
    ("CarSpawnRate", "vehicles", "Frecuencia de coches"),
    ("ZombieAttractionMultiplier", "vehicles", "Ruido de motores (atracción)"),
    ("VehicleEasyUse", "vehicles", "Uso fácil de vehículos"),
    ("InitialGas", "vehicles", "Gasolina inicial"),
    ("FuelStationGasInfinite", "vehicles", "Gasolineras infinitas"),
    ("FuelStationGasMin", "vehicles", "Gasolina mín. en surtidores"),
    ("FuelStationGasMax", "vehicles", "Gasolina máx. en surtidores"),
    ("FuelStationGasEmptyChance", "vehicles", "Surtidores vacíos (%)"),
    ("LockedCar", "vehicles", "Coches cerrados"),
    ("CarGasConsumption", "vehicles", "Consumo de gasolina"),
    ("CarGeneralCondition", "vehicles", "Estado de los coches"),
    ("CarDamageOnImpact", "vehicles", "Daño en choques"),
    ("DamageToPlayerFromHitByACar", "vehicles", "Daño por atropello"),
    ("TrafficJam", "vehicles", "Atascos de tráfico"),
    ("CarAlarm", "vehicles", "Alarmas de coche"),
    ("PlayerDamageFromCrash", "vehicles", "Daño al jugador por choque"),
    ("SirenShutoffHours", "vehicles", "Horas hasta apagar sirenas"),
    ("ChanceHasGas", "vehicles", "Probabilidad de tener gasolina"),
    ("RecentlySurvivorVehicles", "vehicles", "Vehículos de supervivientes"),
    ("MultiHitZombies", "combat", "Golpear a varios zombis"),
    ("RearVulnerability", "combat", "Vulnerabilidad por la espalda"),
    ("SirenEffectsZombies", "vehicles", "Sirenas atraen zombis"),
    ("AnimalStatsModifier", "farm", "Necesidades de animales"),
    ("AnimalMetaStatsModifier", "farm", "Necesidades (fuera de vista)"),
    ("AnimalPregnancyTime", "farm", "Duración del embarazo"),
    ("AnimalAgeModifier", "farm", "Envejecimiento de animales"),
    ("AnimalMilkIncModifier", "farm", "Producción de leche"),
    ("AnimalWoolIncModifier", "farm", "Producción de lana"),
    ("AnimalRanchChance", "farm", "Animales en granjas"),
    ("AnimalGrassRegrowTime", "farm", "Rebrote de pasto (horas)"),
    ("AnimalMetaPredator", "farm", "Depredadores simulados"),
    ("AnimalMatingSeason", "farm", "Temporada de apareamiento"),
    ("AnimalEggHatch", "farm", "Eclosión de huevos"),
    ("AnimalSoundAttractZombies", "farm", "Sonidos de animales atraen zombis"),
    ("AnimalTrackChance", "farm", "Huellas de animales"),
    ("AnimalPathChance", "farm", "Pasos de animales"),
    ("MaximumRatIndex", "world", "Índice máx. de ratas"),
    ("DaysUntilMaximumRatIndex", "world", "Días hasta el máx. de ratas"),
    ("MetaKnowledge", "character", "Conocimiento de medios"),
    ("SeeNotLearntRecipe", "character", "Ver recetas no aprendidas"),
    ("MaximumLootedBuildingRooms", "loot", "Habitaciones máx. saqueadas"),
    ("EnablePoisoning", "character", "Envenenamiento de comida"),
    ("MaggotSpawn", "world", "Gusanos en cadáveres"),
    ("LightBulbLifespan", "utilities", "Vida de las bombillas"),
    ("FishAbundance", "nature", "Abundancia de peces"),
    ("LevelForMediaXPCutoff", "character", "Nivel límite de XP por medios"),
    ("LevelForDismantleXPCutoff", "character", "Nivel límite de XP por desmontar"),
    ("BloodSplatLifespanDays", "world", "Días de las manchas de sangre"),
    ("LiteratureCooldown", "character", "Espera entre lecturas (días)"),
    ("NegativeTraitsPenalty", "character", "Penalización de rasgos negativos"),
    ("MinutesPerPage", "character", "Minutos por página"),
    ("KillInsideCrops", "farm", "Cultivos mueren en interiores"),
    ("PlantGrowingSeasons", "farm", "Estaciones de cultivo"),
    ("PlaceDirtAboveground", "farm", "Tierra sobre el suelo"),
    ("FarmingSpeedNew", "farm", "Velocidad de cultivo (valor)"),
    ("FarmingAmountNew", "farm", "Cantidad de cosecha"),
    ("MaximumLooted", "loot", "Edificios ya saqueados (máx. %)"),
    ("DaysUntilMaximumLooted", "loot", "Días hasta el máx. de saqueo"),
    ("RuralLooted", "loot", "Saqueo en zonas rurales"),
    ("MaximumDiminishedLoot", "loot", "Reducción máx. de botín"),
    ("DaysUntilMaximumDiminishedLoot", "loot", "Días hasta la reducción máx."),
    ("MuscleStrainFactor", "combat", "Fatiga muscular"),
    ("DiscomfortFactor", "combat", "Incomodidad por objetos"),
    ("WoundInfectionFactor", "combat", "Infección de heridas"),
    ("NoBlackClothes", "character", "Sin ropa negra"),
    ("EasyClimbing", "character", "Escalada fácil"),
    ("MaximumFireFuelHours", "world", "Horas máx. de combustible en fuegos"),
    ("FirearmUseDamageChance", "combat", "Daño por probabilidad (armas de fuego)"),
    ("FirearmNoiseMultiplier", "combat", "Ruido de disparos"),
    ("FirearmJamMultiplier", "combat", "Atascos de armas"),
    ("FirearmMoodleMultiplier", "combat", "Efecto del ánimo en la puntería"),
    ("FirearmWeatherMultiplier", "combat", "Efecto del clima en la puntería"),
    ("FirearmHeadGearEffect", "combat", "Cascos afectan la puntería"),
    ("ClayLakeChance", "nature", "Arcilla en lagos"),
    ("ClayRiverChance", "nature", "Arcilla en ríos"),
    ("GeneratorTileRange", "utilities", "Alcance del generador"),
    ("GeneratorVerticalPowerRange", "utilities", "Pisos que alimenta el generador"),
    ("XpMultiplier", "xp", "Multiplicador de XP"),
    ("Basement.SpawnFrequency", "world", "Frecuencia de sótanos"),
    ("Map.AllowMiniMap", "map", "Minimapa"),
    ("Map.AllowWorldMap", "map", "Mapa mundial"),
    ("Map.MapAllKnown", "map", "Mapa revelado desde el inicio"),
    ("Map.MapNeedsLight", "map", "El mapa necesita luz"),
    ("ZombieLore.Speed", "lore", "Velocidad"),
    ("ZombieLore.SprinterPercentage", "lore", "Corredores (%)"),
    ("ZombieLore.Strength", "lore", "Fuerza"),
    ("ZombieLore.Toughness", "lore", "Resistencia"),
    ("ZombieLore.Transmission", "lore", "Transmisión"),
    ("ZombieLore.Mortality", "lore", "Mortalidad"),
    ("ZombieLore.Reanimate", "lore", "Reanimación"),
    ("ZombieLore.Cognition", "lore", "Cognición"),
    ("ZombieLore.DoorOpeningPercentage", "lore", "Zombis que abren puertas (%)"),
    ("ZombieLore.CrawlUnderVehicle", "lore", "Arrastrarse bajo vehículos"),
    ("ZombieLore.Memory", "lore", "Memoria"),
    ("ZombieLore.Sight", "lore", "Vista"),
    ("ZombieLore.Hearing", "lore", "Oído"),
    ("ZombieLore.SpottedLogic", "lore", "Lógica de avistamiento"),
    ("ZombieLore.ThumpNoChasing", "lore", "Golpear sin perseguir"),
    ("ZombieLore.ThumpOnConstruction", "lore", "Golpear construcciones"),
    ("ZombieLore.ActiveOnly", "lore", "Activos solo en ciertas horas"),
    ("ZombieLore.TriggerHouseAlarm", "lore", "Activar alarmas de casas"),
    ("ZombieLore.ZombiesDragDown", "lore", "Arrastran al suelo"),
    ("ZombieLore.ZombiesCrawlersDragDown", "lore", "Reptantes arrastran al suelo"),
    ("ZombieLore.ZombiesFenceLunge", "lore", "Saltan vallas"),
    ("ZombieLore.ZombiesArmorFactor", "lore", "Factor de armadura"),
    ("ZombieLore.ZombiesMaxDefense", "lore", "Defensa máxima"),
    ("ZombieLore.ChanceOfAttachedWeapon", "lore", "Prob. de arma clavada"),
    ("ZombieLore.ZombiesFallDamage", "lore", "Daño por caída"),
    ("ZombieLore.DisableFakeDead", "lore", "Sin zombis que fingen estar muertos"),
    ("ZombieLore.PlayerSpawnZombieRemoval", "lore", "Quitar zombis al aparecer"),
    ("ZombieLore.FenceThumpersRequired", "lore", "Zombis para dañar valla alta"),
    ("ZombieLore.FenceDamageMultiplier", "lore", "Daño a vallas"),
    ("ZombieConfig.PopulationMultiplier", "zconf", "Multiplicador de población"),
    ("ZombieConfig.PopulationStartMultiplier", "zconf", "Población al inicio"),
    ("ZombieConfig.PopulationPeakMultiplier", "zconf", "Población en el pico"),
    ("ZombieConfig.PopulationPeakDay", "zconf", "Día del pico"),
    ("ZombieConfig.RespawnHours", "zconf", "Horas de reaparición"),
    ("ZombieConfig.RespawnUnseenHours", "zconf", "Horas sin ver para reaparecer"),
    ("ZombieConfig.RespawnMultiplier", "zconf", "Fracción que reaparece"),
    ("ZombieConfig.RedistributeHours", "zconf", "Horas de redistribución"),
    ("ZombieConfig.FollowSoundDistance", "zconf", "Distancia de seguimiento de sonido"),
    ("ZombieConfig.RallyGroupSize", "zconf", "Tamaño de grupo"),
    ("ZombieConfig.RallyGroupSizeVariance", "zconf", "Variación del grupo (%)"),
    ("ZombieConfig.RallyTravelDistance", "zconf", "Distancia de agrupación"),
    ("ZombieConfig.RallyGroupSeparation", "zconf", "Separación entre grupos"),
    ("ZombieConfig.RallyGroupRadius", "zconf", "Radio del grupo"),
    ("ZombieConfig.ZombiesCountBeforeDelete", "zconf", "Zombis antes de limpiar"),
    ("MultiplierConfig.Global", "xp", "Global"),
    ("MultiplierConfig.GlobalToggle", "xp", "Usar el multiplicador global"),
    ("MultiplierConfig.Fitness", "xp", "Estado físico"),
    ("MultiplierConfig.Strength", "xp", "Fuerza"),
    ("MultiplierConfig.Sprinting", "xp", "Carrera"),
    ("MultiplierConfig.Lightfoot", "xp", "Pies ligeros"),
    ("MultiplierConfig.Nimble", "xp", "Destreza"),
    ("MultiplierConfig.Sneak", "xp", "Sigilo"),
    ("MultiplierConfig.Pottery", "xp", "Alfarería"),
    ("MultiplierConfig.Carving", "xp", "Tallar"),
    ("MultiplierConfig.Husbandry", "xp", "Cuidado animal"),
    ("MultiplierConfig.Tracking", "xp", "Rastreo"),
    ("MultiplierConfig.Blacksmith", "xp", "Herrería"),
    ("MultiplierConfig.Butchering", "xp", "Carnicería"),
    ("MultiplierConfig.Glassmaking", "xp", "Cristalería"),
];

type Map = HashMap<&'static str, (&'static str, &'static str)>;

fn build(t: Table) -> Map {
    t.iter().map(|(k, s, l)| (*k, (*s, *l))).collect()
}

pub fn lookup(lua: bool, path: &str) -> Option<(&'static str, &'static str)> {
    static I: OnceLock<Map> = OnceLock::new();
    static L: OnceLock<Map> = OnceLock::new();
    let m = if lua { L.get_or_init(|| build(LUA)) } else { I.get_or_init(|| build(INI)) };
    m.get(path).copied()
}

/// Categoría por reglas de prefijo para claves que no están en la tabla (versiones nuevas del juego).
pub fn guess_ini(key: &str) -> &'static str {
    let k = key;
    if k.starts_with("AntiCheat") {
        "anticheat"
    } else if k.starts_with("Discord") || k.starts_with("Chat") || k.starts_with("Voice") || k.starts_with("DisableRadio") || k.contains("Webhook") || k.contains("BadWord") || k.contains("GoodWord") {
        "chat"
    } else if k.starts_with("RCON") || k.ends_with("Logs") {
        "admin"
    } else if k.starts_with("Backups") || k.starts_with("Save") {
        "save"
    } else if k.to_ascii_lowercase().starts_with("safehouse") || k.starts_with("Faction") {
        "safehouse"
    } else if k.starts_with("PVP") || k.starts_with("Safety") || k.starts_with("War") {
        "pvp"
    } else if k.contains("Port") || k.to_ascii_lowercase().contains("_ip") || k.starts_with("Login") || k.starts_with("Steam") || k.contains("Ping") || k.contains("Packet") {
        "net"
    } else if k.starts_with("Mod") || k.starts_with("Workshop") || k.starts_with("Map") {
        "mods"
    } else if k.starts_with("Player") || k.starts_with("Spawn") || k.contains("Username") {
        "players"
    } else {
        "other"
    }
}

pub fn guess_lua(path: &str, table: &str) -> String {
    match table {
        "ZombieLore" => return "lore".into(),
        "ZombieConfig" => return "zconf".into(),
        "MultiplierConfig" => return "xp".into(),
        "Map" => return "map".into(),
        "" => {}
        t => return t.to_ascii_lowercase(), // tabla nueva: su propia categoría
    }
    let k = path;
    let s = if k.contains("Loot") {
        "loot"
    } else if k.starts_with("Animal") || k.starts_with("Plant") || k.starts_with("Farming") {
        "farm"
    } else if k.starts_with("Zombie") {
        "zombies"
    } else if k.starts_with("Car") || k.starts_with("Vehicle") || k.starts_with("Fuel") {
        "vehicles"
    } else if k.starts_with("Generator") || k.contains("Shut") || k.contains("Elec") {
        "utilities"
    } else if k.starts_with("Firearm") || k.contains("Injury") {
        "combat"
    } else if k.contains("Xp") || k.contains("XP") {
        "xp"
    } else {
        "other"
    };
    s.into()
}

pub fn section_label(lua: bool, id: &str) -> Option<&'static str> {
    let t = if lua { LUA_SECTIONS } else { INI_SECTIONS };
    t.iter().find(|(i, _)| *i == id).map(|(_, l)| *l)
}

pub fn section_order(lua: bool, id: &str) -> usize {
    let t = if lua { LUA_SECTIONS } else { INI_SECTIONS };
    t.iter().position(|(i, _)| *i == id).unwrap_or(match id {
        "other" => 10_000,
        _ => 5_000,
    })
}

/// Claves que son texto aunque su valor parezca un número.
pub fn force_text(key: &str) -> bool {
    matches!(key, "PublicName" | "PublicDescription" | "ServerWelcomeMessage" | "Seed" | "BadWordReplacement" | "SpawnItems" | "Map" | "Mods" | "WorkshopItems" | "SpawnPoint")
}

/// Separador de las claves que son listas.
pub fn list_separator(key: &str) -> Option<&'static str> {
    match key {
        "Mods" | "WorkshopItems" | "Map" | "ClientCommandFilter" | "ClientActionLogs" => Some(";"),
        "ChatStreams" | "SpawnItems" => Some(","),
        "LootItemRemovalList" | "WorldItemRemovalList" => Some(", "),
        _ => None,
    }
}

pub fn is_secret(leaf: &str) -> bool {
    let l = leaf.to_ascii_lowercase();
    l.contains("password") || l.contains("token") || l.contains("webhook") || l.contains("secret")
}
