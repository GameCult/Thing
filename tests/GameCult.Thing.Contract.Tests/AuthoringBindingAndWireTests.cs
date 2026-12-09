using System.Collections.Immutable;
using System.Reflection;
using GameCult.Caching;
using MessagePack;
using GameCult.Thing.Contract.Authoring;

namespace GameCult.Thing.Contract.Tests;

public sealed class AuthoringBindingAndWireTests
{
    public enum HeroClass
    {
        Warrior = 0,
        [CultInspectorLabel("Arcane Mage")]
        Mage = 1,
        ShadowRogue = 2,
    }

    [MessagePackObject]
    public sealed class HeroStats
    {
        [Key(0)] public int Strength { get; }
        [Key(1)] public int Agility { get; }
        [Key(2)] public int Hp { get; }
        [IgnoreMember] public int ComputedPower => Strength + Agility;

        public HeroStats(int strength, int agility, int hp)
        {
            Strength = strength;
            Agility = agility;
            Hp = hp;
        }
    }

    [MessagePackObject]
    public sealed class EquipmentItem
    {
        [Key(0)] public string ItemId { get; }
        [Key(1)] public string Label { get; }
        [Key(2)] public int Bonus { get; }

        public EquipmentItem(string itemId, string label, int bonus)
        {
            ItemId = itemId;
            Label = label;
            Bonus = bonus;
        }
    }

    [CultDocument("game.test.hero", "game.test.hero.v1")]
    [MessagePackObject]
    public sealed class HeroProfile
    {
        [Key(0)] public string Name { get; }
        [Key(1)] public long Level { get; }
        [Key(2)] public double CritChance { get; }
        [Key(3)] public bool Active { get; }
        [Key(4)] public HeroClass Class { get; }
        [Key(5)] public HeroStats Stats { get; }
        [Key(6)] public string[] Tags { get; }
        [Key(7)] public ImmutableArray<EquipmentItem> Equipment { get; }
        [IgnoreMember] public string Ignored => "secret";

        public HeroProfile(
            string name,
            long level,
            double critChance,
            bool active,
            HeroClass @class,
            HeroStats stats,
            string[] tags,
            ImmutableArray<EquipmentItem> equipment)
        {
            Name = name;
            Level = level;
            CritChance = critChance;
            Active = active;
            Class = @class;
            Stats = stats;
            Tags = tags;
            Equipment = equipment;
        }
    }

    [MessagePackObject]
    public sealed class NotADocument
    {
        [Key(0)] public string Title { get; } = string.Empty;
    }

    public sealed class UnkeyedNested
    {
        public int UnkeyedValue => 42;
    }

    [MessagePackObject]
    public sealed class StringKeyedNested
    {
        [Key("named")] public string Label { get; } = string.Empty;
    }

    [CultDocument("game.test.badnested", "game.test.badnested.v1")]
    [MessagePackObject]
    public sealed class DocWithStringKeyedNested
    {
        [Key(0)] public StringKeyedNested Inner { get; set; } = new();
        [Key(1)] public UnkeyedNested Unkeyed { get; set; } = new();
    }

    [Test]
    public void ThingWire_IsolatedRegistry_RoundTripsAllFiveContractTypesAndStateRecords()
    {
        var wire = ThingWire.ForTypes(typeof(HeroProfile));
        Assert.That(wire.Registry, Is.Not.SameAs(CultDocumentRegistry.Shared));
        Assert.That(wire.Registry, Is.Not.SameAs(ThingWire.Default.Registry));

        var surface = Builders.FullSurface();
        Assert.That(wire.EncodeSurface(surface), Is.EqualTo(Wire.Write(surface)));
        var decodedSurface = wire.DecodeSurface(wire.EncodeSurface(surface));
        Assert.That(decodedSurface.RecordKey, Is.EqualTo(surface.RecordKey));

        var comp = Builders.FullComposition();
        var decodedComp = wire.DecodeComposition(wire.EncodeComposition(comp));
        Assert.That(decodedComp.RecordKey, Is.EqualTo(comp.RecordKey));

        var inv = Builders.Invocation();
        var decodedInv = wire.DecodeInvocation(wire.EncodeInvocation(inv));
        Assert.That(decodedInv.InvocationId, Is.EqualTo(inv.InvocationId));

        var result = CommandResult.Completed(inv, 1, 3, true, new OpenSurfaceEffect("thing:surface:p.home"));
        var decodedResult = wire.DecodeResult(wire.EncodeResult(result));
        Assert.That(decodedResult.InvocationId, Is.EqualTo(result.InvocationId));

        var catalog = Builders.FullAssetCatalog();
        var decodedCatalog = wire.DecodeAssetCatalog(wire.EncodeAssetCatalog(catalog));
        Assert.That(decodedCatalog.RecordKey, Is.EqualTo(catalog.RecordKey));

        var hero = new HeroProfile(
            "Aria",
            12,
            0.25,
            true,
            HeroClass.Mage,
            new HeroStats(10, 14, 90),
            new[] { "scout", "guild" },
            ImmutableArray.Create(new EquipmentItem("eq-1", "Staff", 5)));
        var (key, payload) = wire.EncodeState("hero-1", hero);
        Assert.That(key, Is.EqualTo("hero-1"));
        var decodedHero = wire.DecodeState<HeroProfile>(payload);
        Assert.That(decodedHero.Name, Is.EqualTo("Aria"));
        Assert.That(decodedHero.Stats.Hp, Is.EqualTo(90));
        Assert.That(decodedHero.Equipment[0].Label, Is.EqualTo("Staff"));

        var members = wire.SchemaMembers<HeroProfile>();
        Assert.That(members.Select(m => m.MemberName), Is.EqualTo(new[] { "Name", "Level", "CritChance", "Active", "Class", "Stats", "Tags", "Equipment" }));
        Assert.That(ThingWire.StateSchemaOf<HeroProfile>(), Is.EqualTo("game.test.hero.v1"));
        Assert.Throws<InvalidOperationException>(() => ThingWire.StateSchemaOf<NotADocument>());
    }

    [Test]
    public void ThingWire_RegisterIsThreadSafe()
    {
        var wire = ThingWire.ForTypes();
        Parallel.For(0, 16, _ =>
        {
            wire.Register<HeroProfile>();
            Assert.That(wire.SchemaMembers<HeroProfile>(), Has.Count.EqualTo(8));
        });
    }

    [Test]
    public void StateHandle_AstWalk_EmitsMemberNameTopLevel_AndMemberIndexNestedAndIndexed()
    {
        var state = new StateHandle<HeroProfile>("hero-1");

        var topName = state.Bind(h => h.Name);
        Assert.That(topName.Source, Is.TypeOf<StateRef>());
        Assert.That(topName.Path.Steps, Has.Length.EqualTo(1));
        Assert.That(((MemberName)topName.Path.Steps[0]).Name, Is.EqualTo("Name"));

        var nestedHp = state.Bind(h => h.Stats.Hp);
        Assert.That(nestedHp.Path.Steps, Has.Length.EqualTo(2));
        Assert.That(((MemberName)nestedHp.Path.Steps[0]).Name, Is.EqualTo("Stats"));
        Assert.That(((MemberIndex)nestedHp.Path.Steps[1]).Index, Is.EqualTo(2));

        var arrayIndex = state.Bind(h => h.Tags[1]);
        Assert.That(arrayIndex.Path.Steps, Has.Length.EqualTo(2));
        Assert.That(((MemberName)arrayIndex.Path.Steps[0]).Name, Is.EqualTo("Tags"));
        Assert.That(((MemberIndex)arrayIndex.Path.Steps[1]).Index, Is.EqualTo(1));

        var getItemNested = state.Bind(h => h.Equipment[0].Label);
        Assert.That(getItemNested.Path.Steps, Has.Length.EqualTo(3));
        Assert.That(((MemberName)getItemNested.Path.Steps[0]).Name, Is.EqualTo("Equipment"));
        Assert.That(((MemberIndex)getItemNested.Path.Steps[1]).Index, Is.EqualTo(0));
        Assert.That(((MemberIndex)getItemNested.Path.Steps[2]).Index, Is.EqualTo(1));
    }

    [Test]
    public void Binding_RejectsInvalidTypesAttributesAndNonMemberLambdas()
    {
        Assert.Throws<InvalidOperationException>(() => new StateHandle<NotADocument>("bad"));

        var state = new StateHandle<HeroProfile>("hero-1");
        Assert.Throws<ArgumentException>(() => state.Bind(h => h.Ignored));
        Assert.Throws<ArgumentException>(() => state.Bind(h => h.Stats.ComputedPower));
        Assert.Throws<ArgumentException>(() => state.Bind(h => h.Level + 1));
        Assert.Throws<ArgumentException>(() => state.Bind(h => h.Name.Length));
        Assert.Throws<ArgumentException>(() => state.Bind(h => "constant"));
        Assert.Throws<ArgumentException>(() => state.Bind(h => h));

        var dynamicIndex = 0;
        Assert.Throws<ArgumentException>(() => state.Bind(h => h.Tags[dynamicIndex]));
        Assert.Throws<ArgumentException>(() => state.Bind(h => h.Equipment[-1]));

        var badNestedState = new StateHandle<DocWithStringKeyedNested>("bad-nested");
        Assert.Throws<ArgumentException>(() => badNestedState.Bind(d => d.Inner.Label));
        Assert.Throws<ArgumentException>(() => badNestedState.Bind(d => d.Unkeyed.UnkeyedValue));
    }

    [Test]
    public void ItemStateHandle_RecordsVsCollectionMemberVsIdentity()
    {
        var scalarListState = new StateHandle<HeroProfile>("hero-1");
        BoundValue<string>? recordName = null;
        BoundValue<int>? recordNested = null;
        BoundValue<string>? memberLabel = null;
        BoundValue<string>? identity = null;

        ProviderSurface.Define("game.test", "items", 1, "Items", ui =>
        {
            var records = ui.Records<HeroProfile>();
            var hero = ui.State<HeroProfile>("hero-1");
            ui.Column(col =>
            {
                col.Repeat(records, h => h.Name, (rowUi, item) =>
                {
                    recordName = item.Bind(h => h.Name);
                    recordNested = item.Bind(h => h.Stats.Hp);
                    rowUi.Text(recordName);
                });
                col.Repeat(hero.Collection(h => h.Equipment), e => e.ItemId, (rowUi, item) =>
                {
                    memberLabel = item.Bind(e => e.Label);
                    rowUi.Text(memberLabel);
                });
                col.Repeat(hero.Collection(h => h.Tags), x => x, (rowUi, item) =>
                {
                    identity = item.Bind(x => x);
                    rowUi.Text(identity);
                });
            });
        });

        Assert.That(recordName!.Source, Is.TypeOf<StateSourceItem>());
        Assert.That(recordName.Path.Steps, Has.Length.EqualTo(1));
        Assert.That(((MemberName)recordName.Path.Steps[0]).Name, Is.EqualTo("Name"));

        Assert.That(recordNested!.Path.Steps, Has.Length.EqualTo(2));
        Assert.That(((MemberName)recordNested.Path.Steps[0]).Name, Is.EqualTo("Stats"));
        Assert.That(((MemberIndex)recordNested.Path.Steps[1]).Index, Is.EqualTo(2));

        Assert.That(memberLabel!.Source, Is.TypeOf<StateSourceItem>());
        Assert.That(memberLabel.Path.Steps, Has.Length.EqualTo(1));
        Assert.That(((MemberIndex)memberLabel.Path.Steps[0]).Index, Is.EqualTo(1));

        Assert.That(identity!.Path.Steps, Is.Empty);
        _ = scalarListState;
    }

    [Test]
    public void UiText_TypeSafety_RequiresFormatForNumbers_AndRejectsUnformattedImplicitConversions()
    {
        var state = new StateHandle<HeroProfile>("hero-1");

        UiText literal = "hello";
        UiText boundText = state.Bind(h => h.Name);
        UiText formattedLevel = state.Bind(h => h.Level).Format(0, false, "lvl");
        UiText formattedPercent = state.Bind(h => h.CritChance).Format(new NumberFormat(1, true, null));
        UiText formattedDuration = state.Bind(h => h.Level).FormatDuration();
        UiText formattedTimestamp = state.Bind(h => h.Level).FormatTimestamp();
        UiText formattedTextStamp = state.Bind(h => h.Name).FormatTimestamp();
        UiText formattedAffix = state.Bind(h => h.Name).Format(new AffixFormat("[", "]"));

        Assert.That(literal.ToTextSource(), Is.TypeOf<TextLiteral>());
        Assert.That(boundText.ToTextSource(), Is.TypeOf<TextSourceBound>());
        Assert.That(((TextSourceBound)formattedLevel.ToTextSource()).Format, Is.TypeOf<NumberFormat>());
        Assert.That(((TextSourceBound)formattedPercent.ToTextSource()).Format, Is.TypeOf<NumberFormat>());
        Assert.That(((TextSourceBound)formattedDuration.ToTextSource()).Format, Is.TypeOf<FormatDuration>());
        Assert.That(((TextSourceBound)formattedTimestamp.ToTextSource()).Format, Is.TypeOf<FormatTimestamp>());
        Assert.That(((TextSourceBound)formattedTextStamp.ToTextSource()).Format, Is.TypeOf<FormatTimestamp>());
        Assert.That(((TextSourceBound)formattedAffix.ToTextSource()).Format, Is.TypeOf<AffixFormat>());

        var implicitParamTypes = typeof(UiText)
            .GetMethods(BindingFlags.Public | BindingFlags.Static)
            .Where(m => m.Name == "op_Implicit" && m.ReturnType == typeof(UiText))
            .Select(m => m.GetParameters()[0].ParameterType)
            .ToArray();

        Assert.That(implicitParamTypes, Is.EquivalentTo(new[]
        {
            typeof(string),
            typeof(BoundValue<string>),
            typeof(FormattedValue),
        }));
    }
}
