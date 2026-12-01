import Image from 'next/image';
import Head from 'next/head';
import { NextPage, GetStaticProps } from 'next';
import fs from 'fs';
import path from 'path';
import { generateLQIPMap } from '../../lib/lqip';
import { links } from '../../constants/links';
import Button from '../../components/Button/Button';
import Section from '../../components/Utils/Section';
import Container from '../../components/Utils/Container';
import ProjectHero from '../../components/Projects/ProjectHero';
import FeatureCarousel from '../../components/Projects/Carousel/FeatureCarousel';
import GalleryCarousel from '../../components/Projects/Carousel/GalleryCarousel';
import FinaleTile from '../../components/Projects/Carousel/FinaleTile';
import ImageTile from '../../components/Projects/Carousel/ImageTile';
import GalleryTile from '../../components/Projects/Carousel/GalleryTile';
import WatermarkTile from '../../components/Projects/Carousel/WatermarkTile';
import SystemRequirementsSection from '../../components/Projects/SystemRequirementsSection';
import ResourcesSection from '../../components/Projects/ResourcesSection';
import DownloadSection from '../../components/Projects/DownloadSection';

const BackgroundImage = ({ blurDataURL }: { blurDataURL?: string }) => (
    <div className="absolute inset-0 h-full w-screen opacity-5 pointer-events-none">
        <Image
            src="/pages/index/Airfoil.png"
            alt=""
            fill
            className="object-cover"
            sizes="100vw"
            quality={50}
            placeholder="blur"
            blurDataURL={blurDataURL}
        />
    </div>
);

type A380XProps = {
    galleryImages: number[];
    blurDataURLs: Record<string, string>;
};

const A380X: NextPage<A380XProps> = ({ galleryImages, blurDataURLs }) => (
    <>
        <Head>
            <title>The A380 - A380 for X-Plane</title>
        </Head>
        <ProjectHero
            projectHeading="A380 for X-Plane"
            projectTitle="A380"
            projectDescription="Free and open source: the A380 in X-Plane 12 and 11, with realistic systems and FMS logic from FlyByWire, thermodynamic engines and deep systems simulation."
            HeroVideoPoster="/videos/a380x/a380x_showcase_poster.jpg"
            buttons={[
                { label: 'Download', theme: 'primary' as const, link: '/downloads' },
                { label: 'Learn More', theme: 'secondary' as const, onClick: () => document.getElementById('features-section')?.scrollIntoView({ behavior: 'smooth' }) },
            ]}
        />
        <Section id="features-section" className="relative overflow-hidden" theme="light">
            <Container>
                <FeatureCarousel title="Discover the A380" theme="light">
                    <WatermarkTile
                        gradient
                        title="King of the Skies"
                        imageSrc="/img/a380x/feature-a380x-takeoff.webp"
                        imageAlt=""
                        watermarkText="A380"
                        description="The world's largest passenger airliner: a full-length double deck, a 79.8 m wingspan and a 575-tonne maximum take-off weight, now flying in X-Plane 12 and X-Plane 11."
                    />
                    <ImageTile
                        title="Native Cockpit Screens"
                        imageSrc="/img/a380x/feature-avionics-suite.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-avionics-suite.webp']}
                        imageAlt=""
                        description="The PFD, ND, EWD, SD, MFD and OIT are rendered natively inside X-Plane: sharp at any resolution, light on the frame rate, and the same on Windows, macOS and Linux."
                    />
                    <ImageTile
                        title="Realistic Flight Management"
                        imageSrc="/img/a380x/feature-fms.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-fms.webp']}
                        imageAlt=""
                        description="Realistic FMS logic from FlyByWire, in X-Plane: vertical guidance, the 17-page MFD, holds, missed approaches and diversions, fed by X-Plane's navigation data and SimBrief flight plans."
                    />
                    <WatermarkTile
                        gradient
                        title="ECAM"
                        watermarkText="ECAM"
                        imageSrc="/img/a380x/feature-ecam.webp"
                        imageAlt=""
                        description="Realistic flight warning logic from FlyByWire, wired to our own deep systems: hundreds of sensed procedures, with the inhibits and levels the A380 FCOM gives them."
                    />
                    <ImageTile
                        title="Airport Moving Map (OANS)"
                        imageSrc="/img/a380x/feature-oans.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-oans.webp']}
                        imageAlt=""
                        description="The OANS airport map on the ND, drawn from free, open airport data, with no subscription needed."
                    />
                    <WatermarkTile
                        gradient
                        title="Failures That Behave"
                        watermarkText="FAILURES"
                        imageSrc="/img/a380x/feature-fws-emer-proc.webp"
                        imageAlt=""
                        description="Thousands of failures from the EFB, each one feeding the system it breaks: electrical buses, hydraulics, engines, fuel leaks, gear and structure."
                    />
                    <WatermarkTile
                        gradient
                        title="Prepared for Any Situation"
                        watermarkText="QRH"
                        imageSrc="/img/a380x/feature-docs.webp"
                        imageAlt=""
                        description="The full QRH on the EFB: normal checklists for every phase of flight, plus emergency evacuation, emergency descent, ditching, forced landing and every abnormal and emergency procedure, ticked off step by step."
                    />
                    <ImageTile
                        title="Fly-By-Wire Flight Controls"
                        imageSrc="/img/a380x/feature-fly-by-wire-controls.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-fly-by-wire-controls.webp']}
                        imageAlt=""
                        description="Realistic control laws and autoflight logic from FlyByWire, flying X-Plane's own flight model, with flap load relief and hydraulic and electric surface actuation."
                    />
                    <WatermarkTile
                        gradient
                        title="Fuel, Hydraulics & Electrical Systems"
                        imageSrc="/img/a380x/feature-systems.webp"
                        imageAlt=""
                        watermarkText="Systems"
                        description="Realistic fuel, hydraulic and electrical logic from FlyByWire: CG-based fuel transfers and the trim tank, the twin Green/Yellow hydraulic circuits and the AC/DC network, running in X-Plane every frame."
                    />
                    <WatermarkTile
                        gradient
                        title="Thermodynamic Engines"
                        watermarkText="THERMO"
                        imageSrc="/img/a380x/feature-thermo.webp"
                        imageAlt=""
                        description="Each engine runs a gas-path model calibrated to ICAO engine data: compressor, combustor enthalpy and turbine temperatures, a start sequence that meters fuel against temperature, hot-section damage past its limits, and oil that heats with bearing wear."
                    />
                    <ImageTile
                        title="Deep Systems Simulation"
                        imageSrc="/img/a380x/feature-deep.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-deep.webp']}
                        imageAlt=""
                        description="Eighteen simulated areas underneath the cockpit logic: a hydraulic solver with reservoirs and leaks, a four-battery electrical network, APU combustion, bleed and cabin pressure, each with its own sensors and failures."
                    />
                    <WatermarkTile
                        gradient
                        title="397 Circuit Breakers"
                        watermarkText="C/B"
                        imageSrc="/img/a380x/feature-breakers.webp"
                        imageAlt=""
                        description="Every breaker sits on its real bus and can be pulled or trip. A pulled breaker takes the power away from what it feeds, so the screen goes dark, the battery disconnects or the fire loop reports a fault, just as it would on the aircraft."
                    />
                    <WatermarkTile
                        gradient
                        title="Brakes and Tyres That Heat Up"
                        watermarkText="HEAT"
                        imageSrc="/img/a380x/feature-tyres.webp"
                        imageAlt=""
                        description="Brake heat soaks into the tyres, tyre pressure follows the gas law as they warm and cool, fuse plugs melt and tyres burst, all read by the tyre pressure and brake temperature sensors the ECAM watches."
                    />
                    <ImageTile
                        title="Structure That Can Break"
                        imageSrc="/img/a380x/feature-structure.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-structure.webp']}
                        imageAlt=""
                        description="Wings, tail and pylons break past their limits; engines, flaps and other parts separate and fall away, with uncontained debris and the fuel and hydraulic leaks that follow."
                    />
                    <ImageTile
                        title="Build Your Aircraft"
                        imageSrc="/img/a380x/feature-environment.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-environment.webp']}
                        imageAlt=""
                        description="Pick the texture size, the normal maps, and a full or decimated cockpit and cabin in the installer: FlyByWire's complete model, or a lighter one for older computers."
                    />
                    <WatermarkTile
                        gradient
                        title="Your Choice of Sounds"
                        imageSrc="/img/a380x/feature-sounds.webp"
                        imageAlt=""
                        watermarkText="Sounds"
                        description="FlyByWire's A380 sound set or the FTSiM+ pack, switchable at any time from the EFB."
                    />
                    <ImageTile
                        title="Ground Crew and Jet Bridges"
                        imageSrc="/img/a380x/feature-wing-flex.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-wing-flex.webp']}
                        imageAlt=""
                        description="Chocks, service vehicles, a walkaround and jet bridges at the gate, called up from the EFB."
                    />
                    <ImageTile
                        title="An EFB of Its Own"
                        imageSrc="/img/a380x/feature-flypadOS.webp"
                        blurDataURL={blurDataURLs['/img/a380x/feature-flypadOS.webp']}
                        imageAlt=""
                        description="Documents, payload and weight and balance, failures, ground services, pushback and settings, all in the cockpit tablet."
                    />
                    <FinaleTile
                        title="...and much more!"
                        features={[
                            'Circuit Breakers on the EFB',
                            'Engine Damage and Debris',
                            'Fuel Leaks',
                            '32 Liveries',
                            'Weight Variants',
                            'HUD',
                            'Cabin Mood Lighting',
                            'Live IFE',
                            'X-Plane 11 Version',
                            'macOS and Linux',
                            'Free Installer',
                            'Open Source',
                        ]}
                    />
                </FeatureCarousel>
            </Container>
        </Section>
        <Section className="relative" theme="dark">
            <BackgroundImage blurDataURL={blurDataURLs['/pages/index/Airfoil.png']} />
            <Container>
                <ResourcesSection
                    title="Help and Source"
                    description="Everything about the port lives on GitHub: how to install it, what changed in each release, and where to report a bug."
                    resources={[
                        {
                            description: 'How to install, which files go where, and what the port includes.',
                            button: { label: 'Read Me', theme: 'primary' as const, link: links.readme },
                        },
                        {
                            description: 'Every release with its notes, the installer, and the files it downloads.',
                            button: { label: 'Releases', theme: 'primary' as const, link: links.releases },
                        },
                        {
                            description: "Found a bug? Open an issue with your X-Plane Log.txt; it records the aircraft's state at every start.",
                            button: { label: 'Report a Bug', theme: 'primary' as const, link: links.issues },
                        },
                        {
                            description: 'The full source of the plugin, the converter and the installer, under the GPL v3.',
                            button: { label: 'Source Code', theme: 'primary' as const, link: links.github },
                        },
                    ]}
                />
            </Container>
        </Section>
        <Section theme="light" className="overflow-hidden">
            <Container>
                <GalleryCarousel title="Gallery" theme="light">
                    {galleryImages.map((id) => {
                        const src = `/img/a380x/gallery-${id}.webp`;
                        return (
                            <GalleryTile
                                key={id}
                                imageSrc={src}
                                blurDataURL={blurDataURLs[src]}
                                imageAlt={`A380 gallery image ${id}`}
                            />
                        );
                    })}
                    <FinaleTile
                        title="Share your own!"
                        backgroundImage="/img/a380x/contribute-background.webp"
                        background="rgb(23 30 44 / 0.6)"
                        className="border-0 text-light"
                    >
                        <p className="max-w-md">
                            Got a shot you&apos;re proud of? Share it with us on GitHub and it might end up here.
                        </p>
                        <Button theme="secondary" link={links.issues}>
                            Share on GitHub
                        </Button>
                    </FinaleTile>
                </GalleryCarousel>
            </Container>
        </Section>
        <DownloadSection
            heading="Available For Free"
            description="Get started with the installer: it installs the aircraft, the liveries you pick and every update after that, downloading only what changed."
            buttons={[
                { label: 'Download Installer', theme: 'primary' as const, link: '/downloads' },
                { label: 'All Releases', theme: 'secondary' as const, link: links.releases },
            ]}
        />
        <Section className="relative" theme="dark">
            <BackgroundImage blurDataURL={blurDataURLs['/pages/index/Airfoil.png']} />
            <Container>
                <SystemRequirementsSection
                    project="A380"
                    theme="dark"
                    minimumCPU="X-Plane 12's own minimum"
                    minimumGPU="6 GB of video memory, 1K or 2K textures"
                    minimumMemory="16GB"
                    minimumStorage="8GB free space"
                    minimumNotice="Choose the decimated cockpit and cabin"
                    recommendedCPU="X-Plane 12's recommended"
                    recommendedGPU="8 GB of video memory, 4K textures"
                    recommendedMemory="32GB"
                    recommendedStorage="12GB free space (SSD)"
                    flyingByWireCPU="A current high-end CPU"
                    flyingByWireGPU="12 GB or more of video memory, 8K textures"
                    flyingByWireMemory="32GB or more"
                    flyingByWireStorage="15GB free space (SSD)"
                    disclaimer="Estimates for X-Plane 12. Tell us on GitHub how it runs on yours."
                />
            </Container>
        </Section>
    </>
);

export default A380X;

const FEATURE_IMAGE_PATHS = [
    '/img/a380x/feature-deep.webp',
    '/img/a380x/feature-structure.webp',
    '/img/a380x/feature-avionics-suite.webp',
    '/img/a380x/feature-fms.webp',
    '/img/a380x/feature-oans.webp',
    '/img/a380x/feature-fly-by-wire-controls.webp',
    '/img/a380x/feature-environment.webp',
    '/img/a380x/feature-wing-flex.webp',
    '/img/a380x/feature-flypadOS.webp',
];

const BACKGROUND_IMAGE_PATH = '/pages/index/Airfoil.png';

export const getStaticProps: GetStaticProps<A380XProps> = async () => {
    const publicDir = path.join(process.cwd(), 'public', 'img', 'a380x');
    const files = fs.readdirSync(publicDir);

    const galleryImages = files
        .filter((file) => file.startsWith('gallery-') && file.endsWith('.webp'))
        .map((file) => {
            const match = file.match(/^gallery-(\d+)\.webp$/);
            return match ? parseInt(match[1], 10) : null;
        })
        .filter((id): id is number => id !== null)
        .sort((a, b) => a - b);

    const galleryPaths = galleryImages.map((id) => `/img/a380x/gallery-${id}.webp`);
    const blurDataURLs = await generateLQIPMap([
        ...FEATURE_IMAGE_PATHS,
        BACKGROUND_IMAGE_PATH,
        ...galleryPaths,
    ]);

    return { props: { galleryImages, blurDataURLs } };
};
