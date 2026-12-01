import Section from '../../components/Utils/Section';
import Container from '../../components/Utils/Container';
import Button from '../../components/Button/Button';

const Installer = () => (
    <Section theme="dark">
        <Container className="grid gap-y-10 lg:grid-cols-3">
            <div className="flex items-center justify-center">
                <div className="grid gap-y-5">
                    <h2>One small installer</h2>
                    <p>
                        Point it at X-Plane, choose your textures, normal maps, cockpit, cabin and sounds, and press Install.
                        Updates download only what changed, and the Liveries button adds any of the 32 liveries.
                    </p>
                    <Button theme="primary" link="/downloads">Download</Button>
                </div>
            </div>

            <div className="-mb-21 -mr-10 lg:col-span-2 lg:m-0 lg:grid lg:p-12">
                <img
                    alt="The A380 for X-Plane installer"
                    src="/pages/index/installerPreview.png"
                    className={`m-0 mx-auto max-h-[620px] w-auto shadow-2xl
                        [transform:perspective(600px)_rotateY(20deg)_rotateX(20deg)_rotateZ(0deg)_scale(0.93)]
                        sm:[transform:perspective(800px)_rotateY(20deg)_rotateX(20deg)_rotateZ(0deg)_scale(0.93)]
                        md:[transform:perspective(1000px)_rotateY(20deg)_rotateX(20deg)_rotateZ(0deg)_scale(0.93)]
                        lg:[transform:perspective(1200px)_rotateY(20deg)_rotateX(20deg)_rotateZ(2deg)_scale(0.95)]
                        xl:[transform:perspective(1400px)_rotateY(20deg)_rotateX(20deg)_rotateZ(2deg)_scale(0.90)]`}
                />
            </div>
        </Container>
    </Section>
);

export default Installer;
