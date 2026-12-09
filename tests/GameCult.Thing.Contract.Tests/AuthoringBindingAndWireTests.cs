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
            typeof(BoundValue<decimal>),
            typeof(FormattedValue),
        }));
    }
}

public sealed class AuthoringBindingAndWireExtraTests
{
    public enum ByteEnum : byte { Alpha = 1, Beta = 2 }

    [Flags]
    public enum PermFlags { None = 0, Read = 1, Write = 2 }

    [CultDocument("game.test.alltypes", "game.test.alltypes.v1")]
    [MessagePackObject]
    public sealed class AllNumericDoc
    {
        [Key(0)] public byte B { get; set; }
        [Key(1)] public sbyte Sb { get; set; }
        [Key(2)] public short S { get; set; }
        [Key(3)] public ushort Us { get; set; }
        [Key(4)] public int I { get; set; }
        [Key(5)] public uint Ui { get; set; }
        [Key(6)] public long L { get; set; }
        [Key(7)] public ulong Ul { get; set; }
        [Key(8)] public float F { get; set; }
        [Key(9)] public double D { get; set; }
        [Key(10)] public decimal Dec { get; set; }
        [Key(11)] public string Text { get; set; } = "";
        [Key(12)] public bool Flag { get; set; }
        [Key(13)] public List<double> DoubleList { get; set; } = new();
        [Key(14)] public ImmutableArray<double> DoubleImm { get; set; } = ImmutableArray<double>.Empty;
        [Key(15)] public IReadOnlyList<double> DoubleRo { get; set; } = Array.Empty<double>();
        [Key(16)] public float[] FloatArr { get; set; } = Array.Empty<float>();
        [Key(17)] public List<float> FloatList { get; set; } = new();
        [Key(18)] public ImmutableArray<float> FloatImm { get; set; } = ImmutableArray<float>.Empty;
        [Key(19)] public IReadOnlyList<float> FloatRo { get; set; } = Array.Empty<float>();
        [Key(20)] public int[] IntArr { get; set; } = Array.Empty<int>();
        [Key(21)] public List<int> IntList { get; set; } = new();
        [Key(22)] public ImmutableArray<int> IntImm { get; set; } = ImmutableArray<int>.Empty;
        [Key(23)] public IReadOnlyList<int> IntRo { get; set; } = Array.Empty<int>();
        [Key(24)] public long[] LongArr { get; set; } = Array.Empty<long>();
        [Key(25)] public List<long> LongList { get; set; } = new();
        [Key(26)] public ImmutableArray<long> LongImm { get; set; } = ImmutableArray<long>.Empty;
        [Key(27)] public IReadOnlyList<long> LongRo { get; set; } = Array.Empty<long>();
        [Key(28)] public List<string> EquipList { get; set; } = new();
        [Key(29)] public string[] EquipArr { get; set; } = Array.Empty<string>();
        [Key(30)] public IReadOnlyList<string> EquipRo { get; set; } = Array.Empty<string>();
        [Key(31)] public ByteEnum SmallEnum { get; set; }
        [Key(32)] public PermFlags Perms { get; set; }
    }

    private static readonly string StaticProp = "static";

    [Test]
    public void ThingWire_DefensiveNullChecks_AndDefaultSingleton()
    {
        var surface = Builders.FullSurface();
        Assert.That(ThingWire.Default.DecodeSurface(ThingWire.Default.EncodeSurface(surface)).RecordKey, Is.EqualTo(surface.RecordKey));
        Assert.Throws<ArgumentNullException>(() => ThingWire.ForTypes((IEnumerable<Type>)null!));
        Assert.Throws<ArgumentException>(() => ThingWire.ForTypes(new Type[] { null! }));
        Assert.Throws<ArgumentNullException>(() => ThingWire.Default.Register(null!));
        Assert.Throws<ArgumentNullException>(() => ThingWire.StateSchemaOf(null!));
        Assert.Throws<ArgumentNullException>(() => ThingWire.Default.SchemaMembers(null!));
        Assert.Throws<ArgumentNullException>(() => ThingWire.Default.EncodeSurface(null!));
        Assert.Throws<ArgumentNullException>(() => ThingWire.Default.DecodeSurface(null!));
        Assert.Throws<ArgumentException>(() => ThingWire.Default.EncodeState("", new AllNumericDoc()));
        Assert.Throws<ArgumentNullException>(() => ThingWire.Default.EncodeState<AllNumericDoc>(null!));
        Assert.Throws<ArgumentNullException>(() => ThingWire.Default.DecodeState<AllNumericDoc>(null!));
    }

    [Test]
    public void Binding_AllNumericFormats_UiNumber_UiBool_UiSeries_AndCollections()
    {
        var s = new StateHandle<AllNumericDoc>("all");
        Assert.Throws<ArgumentException>(() => new StateHandle<AllNumericDoc>(null!));
        Assert.Throws<ArgumentException>(() => new StateHandle<AllNumericDoc>("  "));
        Assert.Throws<ArgumentNullException>(() => s.Bind<string>(null!));
        Assert.Throws<ArgumentException>(() => s.Bind(_ => StaticProp));

        // All binary-numeric Format, Format(NumberFormat), FormatDuration, FormatTimestamp overloads
        // (decimal is excluded because MessagePack-CSharp serializes decimal as a string).
        var numFmt = new NumberFormat(3, false, "u");
        UiText[] texts =
        {
            s.Bind(x => x.B).Format(),
            s.Bind(x => x.Sb).Format(),
            s.Bind(x => x.S).Format(),
            s.Bind(x => x.Us).Format(),
            s.Bind(x => x.I).Format(),
            s.Bind(x => x.Ui).Format(),
            s.Bind(x => x.L).Format(),
            s.Bind(x => x.Ul).Format(),
            s.Bind(x => x.F).Format(),
            s.Bind(x => x.D).Format(),
            s.Bind(x => x.B).Format(numFmt),
            s.Bind(x => x.Sb).Format(numFmt),
            s.Bind(x => x.S).Format(numFmt),
            s.Bind(x => x.Us).Format(numFmt),
            s.Bind(x => x.I).Format(numFmt),
            s.Bind(x => x.Ui).Format(numFmt),
            s.Bind(x => x.L).Format(numFmt),
            s.Bind(x => x.Ul).Format(numFmt),
            s.Bind(x => x.F).Format(numFmt),
            s.Bind(x => x.D).Format(numFmt),
            s.Bind(x => x.B).FormatDuration(),
            s.Bind(x => x.Sb).FormatDuration(),
            s.Bind(x => x.S).FormatDuration(),
            s.Bind(x => x.Us).FormatDuration(),
            s.Bind(x => x.I).FormatDuration(),
            s.Bind(x => x.Ui).FormatDuration(),
            s.Bind(x => x.L).FormatDuration(),
            s.Bind(x => x.Ul).FormatDuration(),
            s.Bind(x => x.F).FormatDuration(),
            s.Bind(x => x.D).FormatDuration(),
            s.Bind(x => x.B).FormatTimestamp(),
            s.Bind(x => x.Sb).FormatTimestamp(),
            s.Bind(x => x.S).FormatTimestamp(),
            s.Bind(x => x.Us).FormatTimestamp(),
            s.Bind(x => x.I).FormatTimestamp(),
            s.Bind(x => x.Ui).FormatTimestamp(),
            s.Bind(x => x.L).FormatTimestamp(),
            s.Bind(x => x.Ul).FormatTimestamp(),
            s.Bind(x => x.F).FormatTimestamp(),
            s.Bind(x => x.D).FormatTimestamp(),
            s.Bind(x => x.Text).Format("<", ">"),
        };
        Assert.That(texts, Has.Length.EqualTo(41));

        // BoundValue<decimal> converts implicitly to UiText with format: null (wire StateValue::Text),
        // and exposes neither numeric Format* extensions nor UiNumber implicit conversion.
        UiText decText = s.Bind(x => x.Dec);
        var decBoundSource = (TextSourceBound)decText.ToTextSource();
        Assert.That(decBoundSource.Format, Is.Null);
        Assert.That(
            typeof(BoundValueExtensions).GetMethods(BindingFlags.Public | BindingFlags.Static)
                .Where(m => m.GetParameters()[0].ParameterType == typeof(BoundValue<decimal>)),
            Is.Empty);
        Assert.That(
            typeof(UiNumber).GetMethods(BindingFlags.Public | BindingFlags.Static)
                .Where(m => m.Name == "op_Implicit" && m.GetParameters()[0].ParameterType == typeof(BoundValue<decimal>)),
            Is.Empty);

        UiNumber[] numbers =
        {
            (byte)1, (sbyte)2, (short)3, (ushort)4, 5, 6u, 7L, 8ul, 9f, 10.0, 11m,
            s.Bind(x => x.B), s.Bind(x => x.Sb), s.Bind(x => x.S), s.Bind(x => x.Us),
            s.Bind(x => x.I), s.Bind(x => x.Ui), s.Bind(x => x.L), s.Bind(x => x.Ul),
            s.Bind(x => x.F), s.Bind(x => x.D),
        };
        Assert.That(numbers, Has.Length.EqualTo(21));
        Assert.That(((NumberLiteral)numbers[0].ToNumberSource()).Value, Is.EqualTo(1.0));
        Assert.That(((NumberSourceBound)numbers[11].ToNumberSource()).Member.Steps, Has.Length.EqualTo(1));

        UiBool litBool = true;
        UiBool boundBool = s.Bind(x => x.Flag);
        Assert.That(((BoolLiteral)litBool.ToBoolSource()).Value, Is.True);
        Assert.That(((BoolSourceBound)boundBool.ToBoolSource()).Member.Steps, Has.Length.EqualTo(1));

        UiSeries[] series =
        {
            s.Bind(x => x.DoubleList), s.Bind(x => x.DoubleImm), s.Bind(x => x.DoubleRo),
            s.Bind(x => x.FloatArr), s.Bind(x => x.FloatList), s.Bind(x => x.FloatImm), s.Bind(x => x.FloatRo),
            s.Bind(x => x.IntArr), s.Bind(x => x.IntList), s.Bind(x => x.IntImm), s.Bind(x => x.IntRo),
            s.Bind(x => x.LongArr), s.Bind(x => x.LongList), s.Bind(x => x.LongImm), s.Bind(x => x.LongRo),
        };
        Assert.That(series, Has.Length.EqualTo(15));
        Assert.That(series[0].ToBind().Format, Is.Null);

        // Collection overloads: List, T[], IReadOnlyList
        Assert.That(((CollectionSourceMember)s.Collection(x => x.EquipList).Source).Member.Steps[0], Is.TypeOf<MemberName>());
        Assert.That(((CollectionSourceMember)s.Collection(x => x.EquipArr).Source).Member.Steps[0], Is.TypeOf<MemberName>());
        Assert.That(((CollectionSourceMember)s.Collection(x => x.EquipRo).Source).Member.Steps[0], Is.TypeOf<MemberName>());
    }

    [Test]
    public void ThingWire_AllFiveContractNullGuards_AndProviderIds_AndFormatAssertions()
    {
        var wire = ThingWire.ForTypes(typeof(AllNumericDoc));
        Assert.Throws<ArgumentNullException>(() => wire.EncodeComposition(null!));
        Assert.Throws<ArgumentNullException>(() => wire.DecodeComposition(null!));
        Assert.Throws<ArgumentNullException>(() => wire.EncodeInvocation(null!));
        Assert.Throws<ArgumentNullException>(() => wire.DecodeInvocation(null!));
        Assert.Throws<ArgumentNullException>(() => wire.EncodeResult(null!));
        Assert.Throws<ArgumentNullException>(() => wire.DecodeResult(null!));
        Assert.Throws<ArgumentNullException>(() => wire.EncodeAssetCatalog(null!));
        Assert.Throws<ArgumentNullException>(() => wire.DecodeAssetCatalog(null!));
        Assert.Throws<ArgumentException>(() => wire.EncodeState("   ", new AllNumericDoc()));
        Assert.Throws<ArgumentNullException>(() => wire.EncodeState("k", (AllNumericDoc)null!));

        var s = new StateHandle<AllNumericDoc>("all-1", "custom.provider");
        Assert.That(s.Key, Is.EqualTo("all-1"));
        Assert.That(s.ProviderId, Is.EqualTo("custom.provider"));
        Assert.That(((StateRef)s.Source).Provider, Is.EqualTo("custom.provider"));

        var outer = new AuthoringBindingAndWireTests.HeroProfile(
            "Other", 1, 0, false, AuthoringBindingAndWireTests.HeroClass.Warrior,
            new AuthoringBindingAndWireTests.HeroStats(1, 1, 1), Array.Empty<string>(),
            ImmutableArray<AuthoringBindingAndWireTests.EquipmentItem>.Empty);
        var state = new StateHandle<AuthoringBindingAndWireTests.HeroProfile>("hero-1");
        Assert.Throws<ArgumentException>(() => state.Bind(_ => outer.Name));
        Assert.Throws<ArgumentNullException>(() => state.Collection<AuthoringBindingAndWireTests.EquipmentItem>((System.Linq.Expressions.Expression<Func<AuthoringBindingAndWireTests.HeroProfile, ImmutableArray<AuthoringBindingAndWireTests.EquipmentItem>>>)null!));

        // Verify Format values on BoundValueExtensions
        var fmtB = (NumberFormat)((TextSourceBound)((UiText)s.Bind(x => x.B).Format(1, true, "pts")).ToTextSource()).Format!;
        Assert.That((fmtB.Precision, fmtB.Percent, fmtB.Unit), Is.EqualTo((1, true, "pts")));
        var fmtF = (NumberFormat)((TextSourceBound)((UiText)s.Bind(x => x.F).Format(3, false, "m")).ToTextSource()).Format!;
        Assert.That((fmtF.Precision, fmtF.Percent, fmtF.Unit), Is.EqualTo((3, false, "m")));
        var fmtD = (NumberFormat)((TextSourceBound)((UiText)s.Bind(x => x.D).Format(4, true, "%")).ToTextSource()).Format!;
        Assert.That((fmtD.Precision, fmtD.Percent, fmtD.Unit), Is.EqualTo((4, true, "%")));
        Assert.That(((TextSourceBound)((UiText)s.Bind(x => x.Dec)).ToTextSource()).Format, Is.Null);
        var fmtAffix = (AffixFormat)((TextSourceBound)((UiText)s.Bind(x => x.Text).Format("[", "]")).ToTextSource()).Format!;
        Assert.That((fmtAffix.Prefix, fmtAffix.Suffix), Is.EqualTo(("[", "]")));

        Assert.Throws<ArgumentNullException>(() => { UiText _ = (string)null!; });
        Assert.Throws<ArgumentNullException>(() => { UiText _ = (BoundValue<string>)null!; });
        Assert.Throws<ArgumentNullException>(() => { UiText _ = (BoundValue<decimal>)null!; });
        Assert.Throws<ArgumentNullException>(() => { UiText _ = (FormattedValue)null!; });
        Assert.Throws<ArgumentNullException>(() => { UiBool _ = (BoundValue<bool>)null!; });
        Assert.Throws<ArgumentNullException>(() => { UiNumber _ = (BoundValue<int>)null!; });
        Assert.Throws<ArgumentNullException>(() => { UiSeries _ = (BoundValue<double[]>)null!; });
        Assert.Throws<ArgumentNullException>(() => ((BoundValue<int>)null!).Format());
        Assert.Throws<ArgumentNullException>(() => s.Bind(x => x.I).Format(null!));
        Assert.Throws<ThingDomainException>(() => s.Bind(x => x.I).Format(-1));
    }

    public abstract class BaseNested
    {
        [Key(0)] public virtual string BaseVal { get; set; } = "";
        [IgnoreMember] public virtual string IgnoredBase { get; set; } = "";
    }

    [MessagePackObject]
    public sealed class DerivedNested : BaseNested
    {
        public override string BaseVal { get; set; } = "";
        public override string IgnoredBase { get; set; } = "";
    }

    [CultDocument("game.test.derived", "game.test.derived.v1")]
    [MessagePackObject]
    public class BaseDoc
    {
        [Key(0)] public string Name { get; set; } = "";
        [IgnoreMember] public virtual string Secret { get; set; } = "";
        [Key(1)] public DerivedNested Child { get; set; } = new();
        [Key(2)] public List<string> Items { get; set; } = new();
    }

    [CultDocument("game.test.derivedchild", "game.test.derivedchild.v1")]
    [MessagePackObject]
    public sealed class DerivedDoc : BaseDoc
    {
        public override string Secret { get; set; } = "";
    }

    [Test]
    public void ThingWire_ForTypesPreRegisters_AndFreshWireRegistersOnStateEncodeDecode_AndInheritedAttrs()
    {
        // Pre-seeded via ForTypes without calling EncodeState first
        var seeded = ThingWire.ForTypes(typeof(AllNumericDoc));
        Assert.That(seeded.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AllNumericDoc)), Is.True);

        // Fresh empty wire lazily registers on Register<T>(), EncodeState, and DecodeState
        var fresh1 = ThingWire.ForTypes();
        Assert.That(fresh1.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AllNumericDoc)), Is.False);
        fresh1.Register<AllNumericDoc>();
        Assert.That(fresh1.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AllNumericDoc)), Is.True);

        var fresh2 = ThingWire.ForTypes();
        var (k, bytes) = fresh2.EncodeState("k1", new AllNumericDoc { Text = "hi" });
        Assert.That(k, Is.EqualTo("k1"));
        Assert.That(fresh2.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AllNumericDoc)), Is.True);

        var fresh3 = ThingWire.ForTypes();
        var decoded = fresh3.DecodeState<AllNumericDoc>(bytes);
        Assert.That(decoded.Text, Is.EqualTo("hi"));
        Assert.That(fresh3.Registry.AllDescriptors.Any(d => d.DocumentType == typeof(AllNumericDoc)), Is.True);

        // Inherited [Key(0)] and [IgnoreMember]
        var dState = new StateHandle<DerivedDoc>("d1");
        var baseVal = dState.Bind(d => d.Child.BaseVal);
        Assert.That(((MemberIndex)baseVal.Path.Steps[1]).Index, Is.EqualTo(0));
        Assert.Throws<ArgumentException>(() => dState.Bind(d => d.Secret));
        Assert.Throws<ArgumentException>(() => dState.Bind(d => d.Child.IgnoredBase));

        // IndexExpression AST node (via Expression.MakeIndex)
        var param = System.Linq.Expressions.Expression.Parameter(typeof(DerivedDoc), "d");
        var itemsProp = System.Linq.Expressions.Expression.Property(param, nameof(BaseDoc.Items));
        var indexerProp = typeof(List<string>).GetProperty("Item")!;
        var idxExpr = System.Linq.Expressions.Expression.MakeIndex(itemsProp, indexerProp, new[] { System.Linq.Expressions.Expression.Constant(2) });
        var lambda = System.Linq.Expressions.Expression.Lambda<Func<DerivedDoc, string>>(idxExpr, param);
        var boundIdx = dState.Bind(lambda);
        Assert.That(((MemberName)boundIdx.Path.Steps[0]).Name, Is.EqualTo("Items"));
        Assert.That(((MemberIndex)boundIdx.Path.Steps[1]).Index, Is.EqualTo(2));
    }
}
